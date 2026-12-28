//! What the sessions answer a client with, and what a close or a start beside it must not lose.

use std::fs;

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::Observation;

use super::*;
use crate::services::transcript::tests::calls::behind_slow_commits;

#[tokio::test(flavor = "multi_thread")]
async fn a_title_is_answered_with_the_protected_values_masked() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.emit(Observation { title: format!("about {SECRET}"), ..Default::default() });
    host.send("send-1", &session, "hello").await.unwrap();
    // Read after the title, and seen in the journal.
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    let (views, _) = host.service.list().await.unwrap();
    let view = &views[0];
    assert!(view.title.starts_with("about ") && !view.title.contains(SECRET), "{}", view.title);
    assert_eq!(view.proto().title, view.title);
    host.stop().await;
}

/// The close is asked for and the actor has not heard of it yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_a_closing_session_is_not_handed_to_the_vendor() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.close_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let closing = tokio::spawn(async move { service.close_command("close-1", &id).await });
    host.vendor.close_gate.entered.notified().await;
    assert!(host.send("send-1", &session, "hello").await.is_err());
    assert!(host.vendor.sent().is_empty(), "{:?}", host.vendor.sent());
    host.vendor.close_gate.release();
    closing.await.unwrap().unwrap();
    host.stop().await;
}

/// A start that ends between the read of the store and the count gives its place back with its
/// row unread: it still counts.
#[tokio::test]
async fn a_place_given_back_during_a_count_is_still_counted() {
    let host = Host::start().await;
    // One at a time: the fake's sessions share their output.
    let first = host.session().await;
    host.service.close_command("close-1", &first).await.unwrap();
    let second = host.service.start_command("start-2", "claude", host.target()).await.unwrap().session_id;
    host.service.close_command("close-2", &second).await.unwrap();
    let home = host.data.dir.join("home/Fugue");
    fs::write(home.join("config.toml"), "[host]\nmax_sessions = 1\n").unwrap();
    let records = host.transcripts.records();
    let (first, second) = (records.snapshot(&first).await.unwrap(), records.snapshot(&second).await.unwrap());
    let held = host.service.reserve(&first).await.unwrap();
    // The storage thread is held, so the count cannot have read the store before the place is back.
    let (inside, reached) = tokio::sync::oneshot::channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let store = Arc::clone(&host.data.store);
    let holder = tokio::spawn(async move {
        store
            .call(move |_| {
                inside.send(()).ok();
                wait.recv().ok();
                Ok(())
            })
            .await
    });
    reached.await.unwrap();
    let mut counting = Box::pin(host.service.reserve(&second));
    assert!(futures::poll!(counting.as_mut()).is_pending());
    drop(held);
    drop(go);
    assert!(counting.await.is_err(), "both were given a place");
    holder.await.unwrap().unwrap();
    host.stop().await;
}

/// On a slow disk each store call waits behind a commit: the titles of a list are one call, however
/// many sessions have one, and the vault that locks after that call gives no title away.
#[tokio::test]
async fn the_titles_of_a_list_are_read_in_one_store_call() {
    let host = Host::asking().await;
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    let titles = |tree: pb::ListSessionTreeResponse| tree.open.iter().map(|node| node.session.title.clone()).collect::<Vec<_>>();
    let mut waits = Vec::new();
    for n in 1..=3 {
        let session = host.service.start_command(&format!("start-{n}"), "claude", host.target()).await.unwrap().session_id;
        host.vendor.emit(Observation { title: format!("title {n}"), ..Default::default() });
        let stored = async {
            while host.transcripts.records().snapshot(&session).await.unwrap().title_payload_id.is_empty() {
                tokio::task::yield_now().await;
            }
        };
        assert!(tokio::time::timeout(Duration::from_secs(30), stored).await.is_ok(), "no title stored; log={}", host.log());
        // One live session at a time: the fake's sessions share their output.
        host.service.close_command(&format!("close-{n}"), &session).await.unwrap();
        let read = host.service.session_tree(host.approvals().as_ref(), request.clone());
        let (tree, waited) = behind_slow_commits(&host.data.store, read, |_| {}).await;
        assert_eq!(titles(tree.unwrap()).first(), Some(&format!("title {n}")));
        waits.push(waited);
    }
    assert_eq!(waits, [waits[0]; 3]);
    let lock = |done: usize| {
        // The sessions and then their titles are read by now.
        if done == 2 {
            host.data.vault.lock();
        }
    };
    let read = host.service.session_tree(host.approvals().as_ref(), request.clone());
    let (tree, _) = behind_slow_commits(&host.data.store, read, lock).await;
    let shown = titles(tree.unwrap());
    assert!(shown.len() == 3 && shown.iter().all(|title| !title.starts_with("title ")), "{shown:?}");
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}
