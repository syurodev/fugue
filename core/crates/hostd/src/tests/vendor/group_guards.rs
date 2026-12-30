//! What fails in a group of facts (FUG-668) fails as it would alone, and the guards of a group that only a source of
//! its own can reach: its bounds where nothing else cuts it, and the vault between two reads.

use std::sync::Mutex;

use fugue_vendor_contract::Observation;

use super::faults::run_sql;
use super::group::{call, calls, reaches, running, started};
use super::*;

async fn ids(host: &Host, session: &str) -> Vec<String> {
    calls(host, session).await.into_iter().map(|(id, _)| id).collect()
}

/// Says the calls of `ids` in one go, and returns what of them is stored once the session has failed.
async fn refused(prepare: &str, said: &[&str]) -> Vec<String> {
    let (host, session, _) = running().await;
    if !prepare.is_empty() {
        run_sql(&host, prepare.to_owned()).await;
    }
    for id in said {
        host.vendor.emit(started(&session, id));
    }
    host.until(&session, of("VendorSessionClosed")).await;
    assert!(host.log().contains("operation=record_item"), "{}", host.log());
    let stored = ids(&host, &session).await;
    host.stop().await;
    stored
}

#[tokio::test]
async fn a_row_the_store_refuses_fails_as_alone_and_keeps_those_before_it() {
    let trigger = "CREATE TEMP TRIGGER refused BEFORE INSERT ON vendor_transcript_items WHEN NEW.item_id='call-3'
                   BEGIN SELECT RAISE(ABORT, 'refused'); END";
    let stored = refused(trigger, &["call-0", "call-1", "call-2", "call-3", "call-4"]).await;
    assert_eq!(stored, ["call-0", "call-1", "call-2"]);
}

#[tokio::test]
async fn a_second_item_of_one_id_fails_as_alone_and_keeps_those_before_it() {
    let stored = refused("", &["call-a", "call-b", "call-a", "call-c"]).await;
    assert_eq!(stored, ["call-a", "call-b"]);
}

#[tokio::test]
async fn a_full_disk_stores_nothing_of_a_group_and_is_not_tried_again_one_by_one() {
    let (host, session, _) = running().await;
    // Room for small rows and none for a large one.
    let full = host.data.store.call(|conn| {
        let arrange = |err| db_error("arrange a full disk", err);
        conn.execute_batch("CREATE TABLE filler(b); INSERT INTO filler VALUES (zeroblob(400000)); DROP TABLE filler;").map_err(arrange)?;
        let pages: i64 = conn.query_row("PRAGMA page_count", [], |row| row.get(0)).map_err(arrange)?;
        conn.query_row(&format!("PRAGMA max_page_count={pages}"), [], |_| Ok(())).map_err(arrange)
    });
    full.await.unwrap();
    host.vendor.emit(started(&session, "small-0"));
    host.vendor.emit(started(&session, "small-1"));
    let large = call(&session, "large", "running", 0, &"x".repeat(900 << 10));
    host.vendor.emit(Observation { records: vec![large], ..Default::default() });
    host.until(&session, of("VendorSessionClosed")).await;
    assert!(ids(&host, &session).await.is_empty());
    assert!(host.log().contains("operation=record_item"), "{}", host.log());
    host.stop().await;
}

/// Thousands of facts that wait on nothing, so no budget of tokio's cuts a group of them: only its bounds do.
#[tokio::test]
async fn a_message_sent_during_a_flood_is_not_stored_behind_it() {
    let (host, session, at) = running().await;
    host.vendor.script.lock().unwrap().flood = Some((5000, call(&session, "flood", "running", 0, "ls")));
    host.vendor.emit(started(&session, "first"));
    reaches(&host, &session, at + 1).await;
    let message = ops::Message { session_id: session.clone(), text: "and this".to_owned(), attachments: Vec::new(), files: Vec::new() };
    host.service.steer_command("steer-1", message).await.unwrap();
    let early = host.transcripts.records().events_since(&session, at, 1000).await.unwrap();
    let steered = early.iter().any(|event| event.metadata.item_kind == "user_message");
    assert!(steered, "the message waited behind the flood");
    host.vendor.script.lock().unwrap().flood = None;
    host.stop().await;
}

#[tokio::test]
async fn a_vault_lock_between_two_reads_of_a_group_is_told_before_the_next() {
    let (host, session, at) = running().await;
    let told = Arc::new(Mutex::new(Vec::new()));
    let (vault, vendor, seen) = (host.data.vault.clone(), Arc::clone(&host.vendor), Arc::clone(&told));
    host.vendor.script.lock().unwrap().on_read =
        Some(Box::new(move |observation| match observation.records.first().map(|item| item.id.as_str()) {
            Some("call-1") => {
                vault.lock();
            }
            Some("call-2") => seen.lock().unwrap().clone_from(&vendor.holds.lock().unwrap()),
            _ => {}
        }));
    for i in 0..3 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    reaches(&host, &session, at + 3).await;
    host.vendor.script.lock().unwrap().on_read = None;
    assert_eq!(told.lock().unwrap().last(), Some(&false), "the session had not been told of the lock");
    host.stop().await;
}
