//! How many store calls a read makes while another session's commits are slow: each call waits
//! behind the commit queued before it, so the count is what a slow disk costs (FUG-688).

use std::future::Future;
use std::pin::pin;

use fugue_platform::errcode::Error;
use futures::poll;

use super::*;

/// Runs `read` one store call at a time. Ahead of each call a commit is queued and held until the
/// call is queued behind it, as a slow disk holds it. Returns what `read` answered and how many
/// commits it waited for. `after` runs when the calls up to that number are done and their results
/// not yet looked at.
pub(crate) async fn behind_slow_commits<T>(store: &Arc<Store>, read: impl Future<Output = T>, mut after: impl FnMut(usize)) -> (T, usize) {
    let mut read = pin!(read);
    for waited in 0.. {
        assert!(waited < 1000, "the read does not end");
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut commit = pin!(store.call(move |conn| {
            let _ = held.recv();
            slow_commit(conn)
        }));
        assert!(poll!(commit.as_mut()).is_pending());
        let answer = poll!(read.as_mut());
        drop(release);
        commit.await.unwrap();
        if let std::task::Poll::Ready(answer) = answer {
            return (answer, waited);
        }
        // The queue runs in order: once this one ran, so did the read's call.
        store.call(|_| Ok(())).await.unwrap();
        after(waited + 1);
    }
    unreachable!("the loop only ends by returning")
}

fn slow_commit(conn: &mut fugue_storage::rusqlite::Connection) -> Result<(), Error> {
    conn.execute("UPDATE vendor_sessions SET updated_at=updated_at WHERE state <> 'closed'", [])
        .map(drop)
        .map_err(|err| db_error("commit", err))
}

fn message(text: &str) -> String {
    format!("{{\"Text\":\"{text}\"}}")
}

/// A turn of `count` messages.
async fn messages(host: &Host, count: usize, text: &str) {
    let mut at = host.turn().await;
    for n in 0..count {
        at = host.item(at, &format!("m{n:03}"), Kind::AssistantMessage, &message(&format!("{n:03} {text}"))).await;
    }
}

#[tokio::test]
async fn a_cold_page_and_its_rows_wait_for_two_commits_whatever_their_length() {
    for count in [1, 200] {
        let host = Host::start().await;
        messages(&host, count, "said").await;
        let (page, waited) = behind_slow_commits(&host.store, host.service.page("s", 0, 0), |_| {}).await;
        let page = page.unwrap();
        assert_eq!((page.entries.len(), waited), (count, 2), "page");
        assert!(holds(&page, "000 said"));
        // Cold again: the views of the page are in the cache.
        host.service.views.clear();
        let request = rows_request();
        let (rows, waited) = behind_slow_commits(&host.store, host.service.rows(&request), |_| {}).await;
        let rows = rows.unwrap();
        assert_eq!((rows.items.len(), waited), (count, 2), "rows");
        host.stop().await;
    }
}

#[tokio::test]
async fn what_waits_for_the_vendor_costs_no_call_of_its_own() {
    let host = Host::start().await;
    let mut at = host.turn().await;
    for (id, status) in [("asked", ""), ("first", "awaiting_vendor"), ("second", "awaiting_vendor")] {
        let metadata = ItemMetadata { status: status.to_owned(), ..ItemMetadata::default() };
        let content = Some(Secret::new(message(id).into_bytes()));
        let item =
            Item { id: id.to_owned(), turn_id: "t".to_owned(), kind: "user_message".to_owned(), content, metadata, ..Item::default() };
        let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
        at = host.service.store.append("s", at, event).await.unwrap();
    }
    host.service.set_waiting("s", vec!["first".to_owned(), "not stored".to_owned(), "second".to_owned()]);
    let request = rows_request();
    let (rows, waited) = behind_slow_commits(&host.store, host.service.rows(&request), |_| {}).await;
    let ids: Vec<String> = rows.unwrap().items.into_iter().map(|item| item.item_id).collect();
    assert_eq!((ids, waited), (vec!["asked".to_owned(), "first".to_owned(), "second".to_owned()], 2));
    host.stop().await;
}

#[tokio::test]
async fn payloads_past_the_bytes_of_one_call_are_read_in_the_next() {
    let host = Host::start().await;
    messages(&host, 6, &"long ".repeat(180_000)).await;
    let (page, waited) = behind_slow_commits(&host.store, host.service.page("s", 0, 0), |_| {}).await;
    assert_eq!((page.unwrap().entries.len(), waited), (6, 3));
    host.stop().await;
}

#[tokio::test]
async fn a_lock_between_two_calls_of_payloads_leaves_nothing_decrypted() {
    for rows in [false, true] {
        let host = Host::start().await;
        messages(&host, 6, &"hidden-words ".repeat(70_000)).await;
        let lock = |done: usize| {
            if done == 2 {
                host.vault.lock();
            }
        };
        let (all_there, shown, waited) = if rows {
            let request = rows_request();
            let (answer, waited) = behind_slow_commits(&host.store, host.service.rows(&request), lock).await;
            let answer = answer.unwrap();
            (answer.items.len() == 6, holds(&answer, "hidden-words"), waited)
        } else {
            let (page, waited) = behind_slow_commits(&host.store, host.service.page("s", 0, 0), lock).await;
            let page = page.unwrap();
            (page.entries.len() == 6 && page.entries.iter().all(|entry| entry.content_locked), holds(&page, "hidden-words"), waited)
        };
        assert_eq!((all_there, shown, waited), (true, false, 3), "the second call of payloads was made under the lock, rows={rows}");
        host.stop().await;
    }
}

#[tokio::test]
async fn the_search_for_a_shown_image_reads_a_page_of_messages_in_one_call() {
    let host = Host::start().await;
    let mut at = host.turn().await;
    at = host.item(at, "first", Kind::AssistantMessage, &message("![a](https://example.com/a.png)")).await;
    for n in 0..200 {
        at = host.item(at, &format!("m{n:03}"), Kind::AssistantMessage, &message("said")).await;
    }
    let search = |src: &'static str| host.service.shows_image("s", src);
    let (shown, waited) = behind_slow_commits(&host.store, search("https://example.com/a.png"), |_| {}).await;
    assert_eq!((shown.unwrap(), waited), (true, 2));
    // The items, their messages, and the look that finds nothing older.
    let (shown, waited) = behind_slow_commits(&host.store, search("https://example.com/b.png"), |_| {}).await;
    assert_eq!((shown.unwrap(), waited), (false, 3));
    host.stop().await;
}

/// The lock decision comes after every read: the vault locks once the payloads are read and before
/// the answer, or between the two calls, and nothing decrypted leaves or stays in the cache.
#[tokio::test]
async fn a_lock_after_a_call_leaves_nothing_decrypted() {
    for lock_after in [1, 2] {
        for rows in [false, true] {
            let host = Host::start().await;
            messages(&host, 3, "hidden-words").await;
            let lock = |done: usize| {
                if done == lock_after {
                    host.vault.lock();
                }
            };
            let (locked, shown) = if rows {
                let request = rows_request();
                let answer = behind_slow_commits(&host.store, host.service.rows(&request), lock).await.0.unwrap();
                (answer.items.len() == 3, holds(&answer, "hidden-words"))
            } else {
                let answer = behind_slow_commits(&host.store, host.service.page("s", 0, 0), lock).await.0.unwrap();
                (answer.entries.len() == 3 && answer.entries.iter().all(|entry| entry.content_locked), holds(&answer, "hidden-words"))
            };
            assert_eq!((locked, shown), (true, false), "lock after call {lock_after}, rows={rows}");
            let key = cache::ViewKey { session: "s".to_owned(), item: "m000".to_owned(), revision: 1 };
            assert!(host.service.views.get(&key, host.service.mask.generation()).is_err(), "a view outlived the lock");
            host.stop().await;
        }
    }
}

/// Runs `damage` on the payload `id`. The schema refuses it, as it should: it is done behind its back.
async fn damaged(host: &Host, damage: &'static str, id: String) {
    host.store
        .call(move |conn| {
            let failed = |err| db_error("damage", err);
            let named = "SELECT name FROM sqlite_master WHERE type='trigger' AND tbl_name='vendor_payloads'";
            let triggers = conn
                .prepare(named)
                .map_err(failed)?
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(failed)?
                .collect::<Result<Vec<_>, _>>();
            for name in triggers.map_err(failed)? {
                conn.execute_batch(&format!("DROP TRIGGER \"{name}\"")).map_err(failed)?;
            }
            conn.execute_batch("PRAGMA foreign_keys=OFF").map_err(failed)?;
            conn.execute(damage, [id]).map_err(|err| db_error("damage", err))
        })
        .await
        .unwrap();
}

/// Three subagents, `a` to `c`, in one turn.
async fn subagents(host: &Host) {
    let mut at = host.turn().await;
    for id in ["a", "b", "c"] {
        let metadata = ItemMetadata { task_id: format!("task-{id}"), ..ItemMetadata::default() };
        let content = Some(Secret::new(b"{}".to_vec()));
        let item = Item { id: id.to_owned(), turn_id: "t".to_owned(), kind: "subagent".to_owned(), content, metadata, ..Item::default() };
        let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
        at = host.service.store.append("s", at, event).await.unwrap();
    }
}

#[tokio::test]
async fn a_resume_takes_the_subagents_around_one_that_cannot_be_opened() {
    let host = Host::start().await;
    subagents(&host).await;
    let (items, waited) = behind_slow_commits(&host.store, host.service.subagent_items("s", 10), |_| {}).await;
    assert_eq!((items.unwrap().len(), waited), (3, 2));
    let payload = host.service.store.stored_item("s", "b").await.unwrap().payload_id;
    damaged(&host, "DELETE FROM vendor_payloads WHERE payload_id=?", payload).await;
    let items = host.service.subagent_items("s", 10).await.unwrap();
    assert_eq!(items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
    host.stop().await;
}

#[tokio::test]
async fn a_resume_under_a_lock_stops_at_the_first_payload() {
    let host = Host::start().await;
    subagents(&host).await;
    let lock = |done: usize| {
        if done == 1 {
            host.vault.lock();
        }
    };
    // The list, and one call that the lock ends.
    let (items, waited) = behind_slow_commits(&host.store, host.service.subagent_items("s", 10), lock).await;
    assert_eq!((items.unwrap().len(), waited), (0, 2));
    host.stop().await;
}

#[tokio::test]
async fn the_title_of_an_untitled_session_costs_no_store_call() {
    let host = Host::start().await;
    let info = host.service.store.list_sessions().await.unwrap().remove(0);
    assert!(info.title_payload_id.is_empty());
    let (title, waited) = behind_slow_commits(&host.store, host.service.store.session_title(&info), |_| {}).await;
    assert_eq!((title.is_none(), waited), (true, 0));
    host.stop().await;
}

#[tokio::test]
async fn a_damaged_or_missing_payload_fails_the_read_as_reading_it_alone_does() {
    for damage in ["UPDATE vendor_payloads SET envelope=x'00' WHERE payload_id=?", "DELETE FROM vendor_payloads WHERE payload_id=?"] {
        let host = Host::start().await;
        messages(&host, 3, "said").await;
        let payload = host.service.store.stored_item("s", "m001").await.unwrap().payload_id;
        damaged(&host, damage, payload.clone()).await;
        let alone = host.service.store.open_payload("s", &payload).await.unwrap_err().code();
        assert_eq!(host.service.page("s", 0, 0).await.unwrap_err().code(), alone, "{damage}");
        assert_eq!(host.service.rows(&rows_request()).await.unwrap_err().code(), alone, "{damage}");
        host.stop().await;
    }
}

/// A content the scan could not read is not one it saw (FUG-710).
#[tokio::test]
async fn a_scan_that_could_not_read_an_item_does_not_say_it_saw_all() {
    let host = Host::start().await;
    let at = host.turn().await;
    host.item(at, "read", Kind::ToolCall, r#"{"Title":"Read","Input":"{}","Output":""}"#).await;
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    let scan = async || host.service.named_scan("s", "read.md", until, (8, 500)).await.unwrap().1;
    assert_eq!(scan().await, crate::services::transcript::Scan::Whole);
    let payload = host.service.store.stored_item("s", "read").await.unwrap().payload_id;
    damaged(&host, "UPDATE vendor_payloads SET envelope=x'00' WHERE payload_id=?", payload).await;
    assert_eq!(scan().await, crate::services::transcript::Scan::Older);
    host.stop().await;
}
