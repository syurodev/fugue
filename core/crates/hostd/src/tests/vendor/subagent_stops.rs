//! What a Stop, a cancel of the queued messages and an end of the run leave of what a subagent
//! asked (FUG-665).

use std::sync::atomic::AtomicBool;

use fugue_interaction::MAX_CANCELLED_TURNS;
use fugue_vendor_contract::{Asker, ServerRequest, SubagentAsker};

use super::approvals::permission;
use super::subagent_asks::{asked, AGENT};
use super::*;
use crate::services::vendor::{AnswerGate, Asking, Decided, RequestRelay};

fn unannounced(id: &str, turn: &str) -> ServerRequest {
    ServerRequest { asker: Asker::UnknownSubagent, ..permission(id, turn) }
}

/// A forked skill asks under a name of its own that no run was announced with: it asks as the lead
/// does, and ends with the lead's turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_nobody_announced_asks_in_the_leads_turn_and_ends_with_it() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(unannounced("ask-1", "turn-1")).await;
    let binding = &ticket.request.binding;
    assert_eq!((binding.turn_id.as_str(), binding.worker_name.as_str()), ("turn-1", ""));
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

/// The answer was given before the Stop, or before the run ended and was resumed, and waits for its
/// delivery while the run asks again: the answer is of the scope that ended.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_given_before_a_stop_or_the_runs_end_never_reaches_the_vendor() {
    for stopped in [true, false] {
        let (host, session) = Host::working().await;
        let ticket = host.ask(asked("ask-1")).await;
        host.vendor.answer_gate.hold();
        host.allow(&ticket, "answer-1").await;
        host.vendor.answer_gate.entered.notified().await;
        if stopped {
            host.service.interrupt_command("stop-1", &session).await.unwrap();
            host.vendor.answer_gate.let_others_by();
            host.emit_request(asked("ask-2"));
            assert_eq!(host.answered(1).await, [Host::refused("ask-2")]);
            host.vendor.emit(completed("turn-1"));
            host.until(&session, of("VendorTurnEnded")).await;
        } else {
            host.vendor.answer_gate.let_others_by();
            host.end_agent();
            host.ask(asked("ask-2")).await;
        }
        host.vendor.answer_gate.release();
        let answers = host.answered(if stopped { 2 } else { 1 }).await;
        assert_eq!(answers.last(), Some(&Host::refused("ask-1")), "{stopped} {answers:?}");
        host.stop().await;
    }
}

/// The scopes a Stop ends may be more than the relay remembers as cancelled: the lead's own stopped
/// turn is not the one that goes.
#[tokio::test(flavor = "multi_thread")]
async fn the_scopes_a_stop_ends_do_not_push_out_the_leads_stop() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    let live = host.service.live(&session).unwrap();
    for at in 0..=MAX_CANCELLED_TURNS {
        let asker = SubagentAsker { agent_id: format!("a{at}"), turn_id: "turn-1".to_owned(), description: String::new() };
        live.asked_by(&asker);
    }
    host.vendor.answer_gate.hold();
    host.allow(&ticket, "answer-1").await;
    host.vendor.answer_gate.entered.notified().await;
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    assert!(host.approvals().owner().turn_cancelled(&session, "turn-1"));
    host.vendor.answer_gate.release();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}

/// A Stop that comes right after the request was admitted, before it is opened.
struct StopsNow(Arc<crate::services::vendor::live::Live>, Arc<dyn RequestRelay>, AtomicBool);

impl AnswerGate for StopsNow {
    fn open(&self, turn: &str) -> bool {
        let open = self.0.open(turn);
        if !self.2.swap(true, Ordering::SeqCst) {
            assert!(self.0.interrupt(self.1.as_ref()).is_ok());
        }
        open
    }

    fn record(&self, turn: String, decided: Decided) -> futures::future::BoxFuture<'_, bool> {
        self.0.record(turn, decided)
    }

    fn mode_line(&self) -> futures::future::BoxFuture<'_, tokio::sync::OwnedMutexGuard<()>> {
        self.0.mode_line()
    }

    fn record_mode(&self) -> futures::future::BoxFuture<'_, ()> {
        self.0.record_mode()
    }

    fn undelivered(&self) {
        self.0.undelivered();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_a_request_is_opened_leaves_no_card() {
    let (host, session) = Host::working().await;
    let live = host.service.live(&session).unwrap();
    let request = asked("ask-1");
    let Asker::Subagent(asker) = &request.asker else { panic!("not a subagent") };
    let scope = live.asked_by(asker);
    let gate = StopsNow(Arc::clone(&live), Arc::clone(&host.service.relay), AtomicBool::new(false));
    host.service.relay.relay(Asking {
        session_id: session.clone(),
        workspace_id: host.data.workspace.clone(),
        turn_id: scope,
        request,
        session: Arc::clone(&live.session),
        gate: Arc::new(gate),
    });
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

/// A message is being prepared and has no turn yet: a Stop and a cancel of the queued messages
/// still take back what the subagent asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_before_a_turn_has_a_name_takes_back_what_a_subagent_asked() {
    for cancel_queued in [false, true] {
        // A session that has had no turn: the fake vendor names one only once it has a message.
        let host = Host::asking().await;
        let session = host.session().await;
        host.ask(asked("ask-1")).await;
        host.snapshots.gate.hold();
        let (service, id) = (Arc::clone(&host.service), session.clone());
        let message = ops::Message { session_id: id, text: "again".to_owned(), attachments: Vec::new(), files: Vec::new() };
        let send = tokio::spawn(async move { service.send_command("send-1", message).await });
        host.snapshots.gate.entered.notified().await;
        if cancel_queued {
            host.service.cancel_queued_command("cancel-1", &session).await.unwrap();
        } else {
            assert!(host.service.interrupt_command("stop-1", &session).await.unwrap());
        }
        assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
        assert!(host.approvals().pending().is_empty());
        host.snapshots.gate.release();
        send.await.unwrap().unwrap_err();
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_while_the_queued_messages_of_a_turn_are_cancelled() {
    let (host, session) = Host::working().await;
    host.ask(asked("ask-1")).await;
    host.service.cancel_queued_command("cancel-1", &session).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.emit_request(asked("ask-2"));
    assert_eq!(host.answered(2).await[1], Host::refused("ask-2"));
    assert!(host.approvals().pending().is_empty());
    // The run ends; nothing of it is left to end.
    host.end_agent();
    let live = host.service.live(&session).unwrap();
    assert!(!live.open(&format!("subagent:{AGENT}:2")));
    host.stop().await;
}
