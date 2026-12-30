//! A command id stands for one message, delivered at most once; one that was provably held back
//! stays free.

use fugue_platform::errcode::Code;
use fugue_vendor_contract::Attachment;
use futures::FutureExt;

use super::*;

/// Holds the store's thread until the returned sender is used.
pub(super) async fn hold_store(host: &Host) -> (std::sync::mpsc::Sender<()>, tokio::task::JoinHandle<()>) {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let store = Arc::clone(&host.data.store);
    let holder = tokio::spawn(async move {
        let _ = store.call(move |_| Ok(held.recv().is_ok())).await;
    });
    run_others().await;
    (release, holder)
}

/// A message waiting with its claim queued for the store.
async fn claiming(host: &Host, session: &str) -> (std::sync::mpsc::Sender<()>, tokio::task::JoinHandle<Result<(), failure::Failed>>) {
    host.snapshots.gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.to_owned());
    let sending = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.snapshots.gate.entered.notified().await;
    let (release, _holder) = hold_store(host).await;
    host.snapshots.gate.release();
    run_others().await;
    (release, sending)
}

/// The command is sent again to a host that has forgotten it: delivered, not "unknown".
async fn delivers_again(host: Host, session: &str) {
    assert!(host.vendor.sent().is_empty());
    let (host, _dead) = host.crashed().await;
    host.send("send-1", session, "hello").await.unwrap();
    assert_eq!(host.vendor.sent(), ["hello"]);
    host.stop().await;
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_message_stopped_after_its_claim_can_be_sent_again() {
    let host = Host::start().await;
    let session = host.session().await;
    host.report_handle(&session).await;
    let (release, sending) = claiming(&host, &session).await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    release.send(()).unwrap();
    assert_eq!(sending.await.unwrap().unwrap_err().code, Code::Canceled);
    delivers_again(host, &session).await;
}

#[tokio::test]
async fn a_vault_locked_after_the_claim_keeps_the_message_from_the_vendor() {
    let host = Host::start().await;
    let session = host.session().await;
    host.report_handle(&session).await;
    let (release, sending) = claiming(&host, &session).await;
    let (claimed, after_claim) = std::sync::mpsc::channel();
    // Queued behind the claim: once it has run, the claim is written.
    drop(host.data.store.call(move |_| Ok(claimed.send(()).is_ok())).now_or_never());
    release.send(()).unwrap();
    // Waited for without yielding, so the actor has not gone on yet.
    after_claim.recv().unwrap();
    host.data.vault.lock();
    assert_eq!(sending.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    // The actor now stores that the session no longer waits. A host that took over before would
    // race that write and be refused.
    let stored = async {
        while host.transcripts.records().snapshot(&session).await.unwrap().state != "ready" {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(30), stored).await.is_ok(), "no ready state; log={}", host.log());
    delivers_again(host, &session).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claim_answers_only_the_session_and_the_message_it_was_made_for() {
    let host = Host::start().await;
    let session = host.session().await;
    let records = host.transcripts.records();
    let claim = deliver::Claim::new("send-9", [1; 32]);
    host.send("send-1", &session, "hello").await.unwrap();
    assert!(!claim.delivered(records, &session).await.unwrap());
    let key = command::hex(&command::sha256("send-9"));
    records.claim_command(&session, &key, vec![1; 32]).await.unwrap();
    records.command_delivered(&session, &key).await.unwrap();
    assert!(claim.delivered(records, &session).await.unwrap());
    let other_session = claim.delivered(records, "another").await.unwrap_err();
    let other_message = deliver::Claim::new("send-9", [2; 32]).delivered(records, &session).await.unwrap_err();
    assert_eq!((other_session.code, other_message.code), (Code::VendorCommandConflict, Code::VendorCommandConflict));
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_id_covers_the_attachments_and_the_permission_mode() {
    let host = Host::start().await;
    let session = host.session().await;
    let send = |text: &'static str| {
        let file =
            Attachment { name: "a.txt".to_owned(), media_type: "text/plain".to_owned(), data: Arc::new(text.into()), note: String::new() };
        let message = ops::Message { session_id: session.clone(), text: "read it".to_owned(), attachments: vec![file], files: Vec::new() };
        host.service.send_command("send-1", message)
    };
    send("one").await.unwrap();
    send("one").await.unwrap();
    assert_eq!(send("two").await.unwrap_err().code, Code::VendorCommandConflict);
    let resume = |mode: &str| {
        let profile = start::Profile { permission_mode: mode.to_owned(), ..Default::default() };
        let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile };
        host.service.resume_command("resume-1", &session, target)
    };
    assert_eq!(resume("").await.unwrap_err().code, Code::VendorSessionState);
    assert_eq!(resume("plan").await.unwrap_err().code, Code::VendorCommandConflict);
    host.stop().await;
}
