//! What a subagent asks lives as long as the subagent: with or without a turn of the lead
//! (FUG-665).

use fugue_interaction::Ticket;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::{Asker, Observation, ServerRequest, ServerRequestKind, SubagentAsker};

use super::approvals::{permission, question, reply};
use super::*;
use crate::services::interaction::{Given, Reply};
use crate::services::vendor::AnswerGate;

pub(super) const AGENT: &str = "a126765d55d112c2d";
/// The first scope a session opens for the subagent.
const SCOPE: &str = "subagent:a126765d55d112c2d:1";
const NAME: &str = "slow job";
const COMMAND: &str = "rm -r ./scratch-of-the-test";

/// The request `id` of the subagent that `turn-1` started. It names no turn.
pub(super) fn asked(id: &str) -> ServerRequest {
    let asker = SubagentAsker { agent_id: AGENT.to_owned(), turn_id: "turn-1".to_owned(), description: NAME.to_owned() };
    ServerRequest { asker: Asker::Subagent(asker), ..permission(id, "") }
}

impl Host {
    /// The lead's turn is over and its subagent works on.
    pub(super) async fn between_turns() -> (Self, String) {
        let (host, session) = Self::working().await;
        host.vendor.emit(completed("turn-1"));
        host.until(&session, of("VendorTurnEnded")).await;
        (host, session)
    }

    /// The pending count and second line of the session's row in the list.
    async fn row(&self, session: &str) -> (u32, String) {
        let request = pb::ListSessionTreeRequest { workspace_id: self.data.workspace.clone(), ..Default::default() };
        let tree = self.service.session_tree(self.approvals().as_ref(), request).await.unwrap();
        let mut rows = tree.open.iter().filter_map(|node| node.session.as_option());
        let row = rows.find(|row| row.session_id == session).unwrap();
        (row.pending_count, row.status_line.clone())
    }

    pub(super) fn end_agent(&self) {
        self.vendor.emit(Observation { ended_agents: vec![AGENT.to_owned()], ..Default::default() });
    }

    pub(super) async fn allow(&self, ticket: &Ticket, command: &str) {
        self.approvals().answer(reply(ticket, command, "answered", "allow")).await.unwrap();
    }

    async fn turn_of_the_decision(&self, session: &str) -> String {
        let recorded = self.decisions_recorded(session).await;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].metadata.item_turn_id, "turn-1");
        recorded[0].metadata.turn_id.clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_asks_after_the_turn_ended_and_the_answer_is_recorded() {
    let (host, session) = Host::between_turns().await;
    let ticket = host.ask(asked("ask-1")).await;
    let binding = &ticket.request.binding;
    assert_eq!((binding.turn_id.as_str(), binding.worker_name.as_str()), (SCOPE, NAME));
    assert_eq!(host.state(&session).await, "ready");
    // The session is between turns and its row still says that it needs the user.
    assert_eq!(host.row(&session).await, (1, "needs you \u{b7} 1 request".to_owned()));
    assert!(host.vendor.decisions.lock().unwrap().is_empty());
    host.allow(&ticket, "answer-1").await;
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    assert_eq!(host.turn_of_the_decision(&session).await, "turn-1");
    assert_eq!(host.state(&session).await, "ready");
    assert!(!host.log().contains(COMMAND), "the log holds what was approved");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_of_a_subagent_outlives_the_turn_it_was_shown_in_and_the_next_one() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(asked("ask-1")).await;
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    host.send("send-2", &session, "again").await.unwrap();
    host.vendor.emit(completed("turn-2"));
    // Taken after the end of the turn, so the end was taken.
    host.ask(asked("ask-2")).await;
    let waiting: Vec<_> = host.approvals().pending().into_iter().map(|t| t.request.binding.vendor_request_id.clone()).collect();
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    host.allow(&ticket, "answer-1").await;
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_of_a_subagent_is_answered_between_turns() {
    let (host, _) = Host::between_turns().await;
    let asker = asked("ask-1").asker;
    let ticket = host.ask(ServerRequest { asker, turn_id: String::new(), ..question("ask-1", false) }).await;
    assert_eq!(ticket.request.binding.turn_id, SCOPE);
    let given = Given { question_id: "q1".to_owned(), option_ids: vec!["blue".to_owned()], ..Default::default() };
    let answer = Reply { answers: vec![given], ..reply(&ticket, "answer-1", "answered", "") };
    host.approvals().answer(answer).await.unwrap();
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    host.stop().await;
}

/// The lead without a turn, and with it a run nobody announced, and a run that ended are refused;
/// each refusal says why in one line of the log, with nothing of the request.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_known_subagent_may_ask_without_a_turn() {
    let (host, _) = Host::between_turns().await;
    host.emit_request(permission("ask-lead", ""));
    assert_eq!(host.answered(1).await, [Host::refused("ask-lead")]);
    // The turn a lead's request names is not believed either.
    host.emit_request(permission("ask-stale", "turn-1"));
    assert_eq!(host.answered(2).await[1], Host::refused("ask-stale"));
    // A run the vendor never announced opens no turn of the vendor's either.
    let unannounced = permission("ask-unknown", "vendor-0197a3b0-0000-7000-8000-000000000001");
    host.emit_request(ServerRequest { asker: Asker::UnknownSubagent, ..unannounced });
    assert_eq!(host.answered(3).await[2], Host::refused("ask-unknown"));
    host.emit_request(ServerRequest { asker: Asker::EndedSubagent, ..permission("ask-ended", "turn-1") });
    assert_eq!(host.answered(4).await[3], Host::refused("ask-ended"));
    host.emit_request(ServerRequest { kind: ServerRequestKind::Question, ..asked("ask-blind") });
    assert_eq!(host.answered(5).await[4], Host::refused("ask-blind"));
    assert!(host.approvals().pending().is_empty());
    let log = host.log();
    for (id, why) in [
        ("ask-lead", "no turn is running"),
        ("ask-stale", "no turn is running"),
        ("ask-unknown", "no turn is running"),
        ("ask-ended", "its subagent has ended"),
        ("ask-blind", "it cannot be shown"),
    ] {
        let lines: Vec<_> = log.lines().filter(|line| line.contains(&format!("request_id={id} "))).collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(&format!("a vendor request was refused, {why} ")), "{lines:?}");
    }
    assert!(!log.contains(COMMAND) && !log.contains(NAME), "the log holds what was asked");
    assert!(!log.contains("turn_id=vendor-"), "{log}");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_a_subagent_ends_its_card() {
    let (host, session) = Host::between_turns().await;
    let ticket = host.ask(asked("ask-1")).await;
    host.end_agent();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());
    let late = host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap_err();
    assert_eq!(late.code(), fugue_platform::errcode::Code::InteractionNotFound);
    // A run that is resumed asks under a new scope: what ended stays ended.
    assert_eq!(host.ask(asked("ask-2")).await.request.binding.turn_id, format!("subagent:{AGENT}:2"));
    assert!(host.decisions_recorded(&session).await.is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_a_withdrawal_a_lock_and_a_close_end_what_a_subagent_asked() {
    let (host, session) = Host::between_turns().await;
    // The CLI takes its own request back.
    host.ask(asked("ask-1")).await;
    host.vendor.emit(Observation { cancelled_request_id: "ask-1".to_owned(), ..Default::default() });
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    // A Stop of the running turn takes back what the subagent asked too.
    host.ask(asked("ask-2")).await;
    host.send("send-2", &session, "again").await.unwrap();
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    assert_eq!(host.answered(2).await[1], Host::refused("ask-2"));
    assert!(host.approvals().pending().is_empty());
    // And nothing is asked while the Stop is under way.
    host.emit_request(asked("ask-3"));
    assert_eq!(host.answered(3).await[2], Host::refused("ask-3"));
    host.vendor.emit(completed("turn-2"));
    // The subagent goes on after the Stop and asks again.
    host.ask(asked("ask-4")).await;
    host.data.vault.lock();
    assert_eq!(host.answered(4).await[3], Host::refused("ask-4"));
    host.emit_request(asked("ask-5"));
    assert_eq!(host.answered(5).await[4], Host::refused("ask-5"));
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_of_a_subagent_ends_with_its_session_and_with_the_host() {
    let (host, session) = Host::between_turns().await;
    host.ask(asked("ask-1")).await;
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());

    let second = host.service.start_command("start-2", "claude", host.target()).await.unwrap().session_id;
    host.send("send-2", &second, "hello").await.unwrap();
    host.vendor.emit(completed("turn-2"));
    host.ask(asked("ask-2")).await;
    host.service.close(Duration::from_secs(10)).await;
    assert_eq!(host.answered(2).await[1], Host::refused("ask-2"));
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_of_a_subagent_ends_when_the_vendor_dies() {
    let (host, session) = Host::between_turns().await;
    let ticket = host.ask(asked("ask-1")).await;
    host.vendor.crash();
    host.until(&session, |event| event.metadata.state == "detached" || event.kind == "VendorSessionClosed").await;
    while !host.approvals().pending().is_empty() {
        tokio::task::yield_now().await;
    }
    let late = host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap_err();
    assert_eq!(late.code(), fugue_platform::errcode::Code::InteractionNotFound);
    assert!(host.vendor.decisions.lock().unwrap().iter().all(|(_, allow, _)| !allow));
    host.stop().await;
}

/// The answer was taken and waits for its record when the subagent ends.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_taken_before_its_subagent_ended_never_reaches_the_vendor() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(asked("ask-1")).await;
    host.allow_held_back(&ticket).await;
    let live = host.service.live(&session).unwrap();
    live.agent_ended(AGENT, host.service.relay.as_ref());
    assert!(!live.open(SCOPE));
    host.snapshots.gate.release();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}
