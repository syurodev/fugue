//! A send takes its note of closes before anything it waits for: here the read of its claim.
//!
//! These tests run on one thread, so that yielding is enough to bring a spawned call to where it
//! waits for the store.

use fugue_platform::errcode::Code;

use super::session_end::stopped_session;
use super::*;

/// Keeps the store thread busy until the sender is used or dropped: every later call waits.
async fn hold_store(host: &Host) -> std::sync::mpsc::Sender<()> {
    let (entered, in_store) = tokio::sync::oneshot::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let store = Arc::clone(&host.data.store);
    tokio::spawn(async move {
        let busy = move |_: &mut _| {
            let _ = entered.send(());
            let _ = held.recv();
            Ok(())
        };
        store.call(busy).await
    });
    in_store.await.unwrap();
    release
}

async fn settle() {
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
}

fn send(host: &Host, session: &str) -> tokio::task::JoinHandle<Result<(), failure::Failed>> {
    let (service, id) = (Arc::clone(&host.service), session.to_owned());
    tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "x".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    })
}

#[tokio::test]
async fn a_close_while_a_send_reads_its_claim_is_honoured() {
    for detached in [false, true] {
        let (host, session, _dead) = stopped_session(Parts::default(), detached).await;
        let spawned = host.vendor.specs.lock().unwrap().len();
        let release = hold_store(&host).await;
        let sent = send(&host, &session);
        settle().await;
        let (service, id) = (Arc::clone(&host.service), session.clone());
        let closed = tokio::spawn(async move { service.close_command("close-2", &id).await });
        settle().await;
        release.send(()).unwrap();
        closed.await.unwrap().unwrap();
        let refused = sent.await.unwrap().unwrap_err();
        let asked = (Code::VendorSessionState, failure::CLOSED_WHILE_STARTING);
        assert_eq!((refused.code, refused.message()), asked, "detached={detached}");
        assert_eq!(host.vendor.specs.lock().unwrap().len(), spawned, "a vendor was started: detached={detached}");
        assert!(host.service.live(&session).is_none(), "detached={detached}");
        assert_eq!(host.state(&session).await, "closed", "detached={detached}");
        assert!(host.service.registry().resuming.is_empty(), "detached={detached}");
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_to_a_live_session_leaves_no_note_while_it_is_delivered() {
    let host = Host::start().await;
    let (session, _) = super::session_tools::started(&host, "start-1", super::session_tools::PID).await;
    host.vendor.send_gate.hold();
    let sent = send(&host, &session);
    host.vendor.send_gate.entered.notified().await;
    assert!(host.service.registry().resuming.is_empty());
    host.vendor.send_gate.release();
    sent.await.unwrap().unwrap();
    host.stop().await;
}
