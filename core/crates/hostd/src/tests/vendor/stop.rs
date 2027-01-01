//! Stop: at once, also while the message is still on its way.

use std::sync::atomic::Ordering;

use fugue_interaction::Outcome;
use fugue_platform::errcode::Code;

use super::*;
use crate::services::interaction::Action;

fn sending(host: &Host, session: &str) -> tokio::task::JoinHandle<Result<(), failure::Failed>> {
    let (service, id) = (Arc::clone(&host.service), session.to_owned());
    tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "hello".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_reaches_the_vendor_while_the_send_is_held() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.send_gate.hold();
    let send = sending(&host, &session);
    host.vendor.send_gate.entered.notified().await;
    let done = host.service.interrupt_command("stop-1", &session).await.unwrap();
    assert!(done);
    host.vendor.interrupted.notified().await;
    assert_eq!(host.vendor.interrupts.load(Ordering::SeqCst), 1);
    host.vendor.send_gate.release();
    send.await.unwrap().unwrap();
    // The vendor's own report does not undo that the user stopped it.
    host.vendor.emit(completed("turn-1"));
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!(ended.metadata.outcome, "interrupted");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_before_the_vendor_has_the_message_keeps_it_back() {
    let host = Host::start().await;
    let session = host.session().await;
    host.snapshots.gate.hold();
    let send = sending(&host, &session);
    host.snapshots.gate.entered.notified().await;
    assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
    host.snapshots.gate.release();
    assert_eq!(send.await.unwrap().unwrap_err().code, Code::Canceled);
    assert!(host.vendor.sent().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_with_no_turn_says_so() {
    let host = Host::start().await;
    let session = host.session().await;
    let failed = host.service.interrupt_command("stop-1", &session).await.unwrap_err();
    assert_eq!(failed.code, Code::VendorTurnNotActive);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e23_the_user_s_stop_and_the_close_of_a_session_take_back_what_the_user_was_asked_to_start() {
    let (host, session) = Host::working().await;
    let ask = |id: &str| {
        let action = Action {
            session_id: &session,
            workspace_id: "w1",
            label: "Send",
            body: String::new(),
            changes: true,
            lifetime: Duration::from_secs(600),
        };
        host.approvals().ask_action(id.to_owned(), action).unwrap()
    };
    // What the layer takes back when a call no longer holds.
    ask("action-0");
    host.approvals().retract_action(&session);
    assert!(host.approvals().pending().is_empty());
    let first = ask("action-1");
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    // Counted, for an ask that is still in its checks.
    assert_eq!(host.approvals().stops(&session), 1);
    assert_eq!(host.approvals().action_outcome(&first), Some(Outcome::Cancelled));
    let second = ask("action-2");
    assert_ne!(first, second);
    host.service.close_command("close-1", &session).await.unwrap();
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}
