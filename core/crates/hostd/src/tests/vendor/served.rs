//! What the sessions answer a client with, and what a close or a start beside it must not lose.

use std::fs;

use fugue_vendor_contract::Observation;

use super::*;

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
