//! A vendor's permission requests and questions, from the observation to the answer the vendor
//! gets.

use base64::Engine;
use fugue_interaction::Ticket;
use fugue_platform::errcode::Code;
use fugue_secretstore::SecretService;
use fugue_vendor_contract::{
    Asker, Decision, Observation, QuestionItem, QuestionOption, RequestDetail, RequestOption, ServerRequest, ServerRequestKind,
};

use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::OwnedMutexGuard;

use super::*;
use crate::services::interaction::{Given, Ports as ApprovalPorts, Reply};
use crate::services::vendor::{AnswerGate, Asking, Decided};

/// What the user approves, which no log may hold.
const COMMAND: &str = "rm -r ./scratch-of-the-test";

pub(super) fn open(data: &Data, hub: &Arc<EventHub>, logger: &Arc<HostLogger>, redactor: Arc<Protected>) -> Arc<Approvals> {
    open_at(data, hub, logger, redactor, Arc::new(SystemClock))
}

/// [`open`] with a clock of the test's.
pub(super) fn open_at(
    data: &Data,
    hub: &Arc<EventHub>,
    logger: &Arc<HostLogger>,
    redactor: Arc<Protected>,
    clock: Arc<dyn Clock>,
) -> Arc<Approvals> {
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let values = SecretStore::new(Arc::clone(&data.store), data.vault.clone(), Arc::clone(&clock), Arc::clone(&ids));
    let saved = SecretStore::new(Arc::clone(&data.store), data.vault.clone(), Arc::clone(&clock), Arc::clone(&ids));
    let ports = ApprovalPorts {
        hub: Arc::clone(hub),
        logger: Arc::clone(logger),
        vault: data.vault.clone(),
        secrets: Arc::new(SecretService::new(saved, |_, _, _| {}, || async {})),
        values,
        redactor,
        clock,
        ids,
    };
    Approvals::open(ports).unwrap()
}

pub(super) fn request(id: &str, turn: &str, kind: ServerRequestKind, summary: &str) -> ServerRequest {
    ServerRequest {
        request_id: id.to_owned(),
        turn_id: turn.to_owned(),
        item_id: "toolu_1".to_owned(),
        worker_id: String::new(),
        asker: Asker::Lead,
        method: "can_use_tool".to_owned(),
        kind,
        summary: summary.to_owned(),
        detail: RequestDetail::default(),
        options: Vec::new(),
        option_details: Vec::new(),
        questions: Vec::new(),
        question_options: Vec::new(),
        allow_free_text: false,
    }
}

pub(super) fn permission(id: &str, turn: &str) -> ServerRequest {
    let option = |id: &str, name: &str| RequestOption { id: id.to_owned(), name: name.to_owned(), kind: id.to_owned() };
    ServerRequest {
        detail: RequestDetail::new(format!(r#"{{"command":"{COMMAND}"}}"#)),
        option_details: vec![option("allow", "Allow"), option("allow_session", "Allow for session"), option("deny", "Deny")],
        ..request(id, turn, ServerRequestKind::Confirm, "Bash")
    }
}

pub(super) fn question(id: &str, secret: bool) -> ServerRequest {
    let option = QuestionOption { key: "blue".to_owned(), label: "blue".to_owned(), description: String::new() };
    let item = QuestionItem {
        id: "q1".to_owned(),
        header: "Key".to_owned(),
        question: "Which one?".to_owned(),
        options: if secret { Vec::new() } else { vec![option] },
        secret,
        multi_select: false,
    };
    ServerRequest { questions: vec![item], ..request(id, "turn-1", ServerRequestKind::Question, "Which one?") }
}

pub(super) fn reply(ticket: &Ticket, command: &str, outcome: &str, option: &str) -> Reply {
    Reply {
        command_id: command.to_owned(),
        incarnation: ticket.incarnation.clone(),
        request_id: ticket.request_id.clone(),
        outcome: outcome.to_owned(),
        option_id: option.to_owned(),
        text: String::new(),
        answers: Vec::new(),
        client: "app/test".to_owned(),
    }
}

impl Host {
    pub(super) fn approvals(&self) -> &Arc<Approvals> {
        self.approvals.as_ref().unwrap()
    }

    /// A session with a turn running.
    pub(super) async fn working() -> (Self, String) {
        let host = Self::asking().await;
        let session = host.session().await;
        host.send("send-1", &session, "hello").await.unwrap();
        (host, session)
    }

    pub(super) fn emit_request(&self, request: ServerRequest) {
        self.vendor.emit(Observation { server_request: Some(request), ..Default::default() });
    }

    /// Emits the request and waits until the user is asked.
    pub(super) async fn ask(&self, request: ServerRequest) -> Ticket {
        let id = request.request_id.clone();
        let mut topic = self.hub.subscribe("interaction", None).await.unwrap();
        self.emit_request(request);
        loop {
            let waiting = self.approvals().pending();
            if let Some(ticket) = waiting.into_iter().find(|ticket| ticket.request.binding.vendor_request_id == id) {
                return ticket;
            }
            let woken = tokio::time::timeout(Duration::from_secs(30), topic.next()).await;
            assert!(woken.is_ok(), "the request never reached the user; log={}", self.log());
        }
    }

    /// The vendor's answers, once there are `count`.
    pub(super) async fn answered(&self, count: usize) -> Vec<(String, bool, bool)> {
        let all = async {
            while self.vendor.decisions.lock().unwrap().len() < count {
                self.vendor.resolved.notified().await;
            }
        };
        assert!(tokio::time::timeout(Duration::from_secs(30), all).await.is_ok(), "no answer; log={}", self.log());
        self.vendor.decisions.lock().unwrap().clone()
    }

    /// Allows `ticket` while the actor is busy, so that the record of the answer, and with it the
    /// delivery, waits until `snapshots.gate` is released.
    pub(super) async fn allow_held_back(&self, ticket: &Ticket) {
        self.answer_held_back(ticket, "allow").await;
    }

    /// Answers with `option` while the actor is held: the answer is taken and not yet recorded.
    pub(super) async fn answer_held_back(&self, ticket: &Ticket, option: &str) {
        // The actor is held while it opens a turn of the vendor's own.
        self.snapshots.gate.hold();
        self.emit_request(permission("ask-2", "vendor-0197a3b0-0000-7000-8000-000000000001"));
        let held = tokio::time::timeout(Duration::from_secs(5), self.snapshots.gate.entered.notified());
        assert!(held.await.is_ok(), "the actor was not held; log={}", self.log());
        self.approvals().answer(reply(ticket, "answer-1", "answered", option)).await.unwrap();
        while self.approvals().pending().iter().any(|waiting| waiting.request_id == ticket.request_id) {
            tokio::task::yield_now().await;
        }
    }

    pub(super) fn whole(&self, at: usize) -> Decision {
        self.vendor.answers.lock().unwrap()[at].clone()
    }

    pub(super) async fn decisions_recorded(&self, session: &str) -> Vec<RecordedEvent> {
        self.journal(session).await.into_iter().filter(|event| event.kind == "ApprovalDecided").collect()
    }

    pub(super) async fn sealed(&self, session: &str, event: &RecordedEvent) -> String {
        let plain = self.transcripts.records().open_payload(session, &event.payload_id).await.unwrap();
        String::from_utf8(plain.reveal().clone()).unwrap()
    }

    pub(super) fn refused(id: &str) -> (String, bool, bool) {
        (id.to_owned(), false, true)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allow_reaches_the_vendor_once_and_is_recorded_first() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    assert_eq!(ticket.request.binding.workspace_id, host.data.workspace);
    assert_eq!(ticket.request.binding.tool_name, "Bash");
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    assert!(!host.whole(0).allow_session);
    let recorded = host.decisions_recorded(&session).await;
    let item = recorded[0].metadata.item_metadata.as_ref().unwrap();
    assert_eq!((item.request_kind.as_str(), item.decision.as_str(), item.decider.as_str()), ("can_use_tool", "allow", "user"));
    let body = host.sealed(&session, &recorded[0]).await;
    assert!(body.contains(r#""decision":"allow""#) && body.contains(r#""request_id":"ask-1""#), "{body}");
    // The operation is named by the session, the turn and the vendor's id, each in URL base64.
    let part = |id: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(id);
    let turn = &ticket.request.binding.turn_id;
    assert!(!turn.is_empty());
    let named = format!(r#""operation_id":"vendor:{}:{}:YXNrLTE""#, part(&session), part(turn));
    assert!(body.contains(&named), "{body}");
    // The same command again succeeds; another one is too late.
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    let late = host.approvals().answer(reply(&ticket, "answer-2", "denied", "")).await.unwrap_err();
    assert!(matches!(late.code(), Code::InteractionNotFound | Code::InteractionAlreadyAnswered), "{late}");
    // One command id never stands for two answers.
    let other = host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow_session")).await.unwrap_err();
    assert_eq!(other.code(), Code::InvalidArgument);
    run_others().await;
    assert_eq!(host.vendor.decisions.lock().unwrap().len(), 1);
    assert!(!host.log().contains(COMMAND), "the log holds what was approved");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_grant_and_a_denial_say_what_the_user_chose() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow_session")).await.unwrap();
    host.answered(1).await;
    let granted = host.whole(0);
    assert!(granted.allow && granted.allow_session);

    let ticket = host.ask(permission("ask-2", "turn-1")).await;
    let denial = Reply { text: "not in this directory".to_owned(), ..reply(&ticket, "answer-2", "denied", "") };
    host.approvals().answer(denial).await.unwrap();
    assert_eq!(host.answered(2).await[1], ("ask-2".to_owned(), false, false));
    assert_eq!(host.whole(1).message, "not in this directory");

    let ticket = host.ask(permission("ask-3", "turn-1")).await;
    host.approvals().answer(reply(&ticket, "answer-3", "answered", "deny")).await.unwrap();
    assert_eq!(host.answered(3).await[2], ("ask-3".to_owned(), false, false));
    let labels: Vec<_> =
        host.decisions_recorded(&session).await.into_iter().map(|event| event.metadata.item_metadata.unwrap().decision).collect();
    assert_eq!(labels, ["allow_session", "deny", "deny"]);
    host.stop().await;
}

/// An outcome, option or host start that was not shown changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_something_else_than_what_was_shown_is_refused() {
    let (host, _) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    let cases = [
        (reply(&ticket, "a", "allowed_once", ""), Code::InteractionOptionNotOffered),
        (reply(&ticket, "b", "allowed_session", ""), Code::InteractionOptionNotOffered),
        (reply(&ticket, "c", "answered", "allow_always"), Code::InteractionOptionNotOffered),
        (reply(&ticket, "d", "answered", ""), Code::InvalidArgument),
        (Reply { incarnation: "earlier".to_owned(), ..reply(&ticket, "e", "answered", "allow") }, Code::InteractionStaleIncarnation),
        (Reply { request_id: "other".to_owned(), ..reply(&ticket, "f", "answered", "allow") }, Code::InteractionNotFound),
        (Reply { command_id: String::new(), ..reply(&ticket, "g", "answered", "allow") }, Code::InvalidArgument),
    ];
    for (answer, code) in cases {
        assert_eq!(host.approvals().answer(answer).await.unwrap_err().code(), code);
    }
    assert_eq!(host.approvals().pending().len(), 1);
    run_others().await;
    assert!(host.vendor.decisions.lock().unwrap().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_a_lock_a_withdrawal_and_a_close_refuse_what_waits() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());
    let late = host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap_err();
    assert_eq!(late.code(), Code::InteractionNotFound);
    // A request of the stopped turn that was on its way is not shown.
    host.emit_request(permission("ask-2", "turn-1"));
    assert_eq!(host.answered(2).await[1], Host::refused("ask-2"));
    assert!(host.approvals().pending().is_empty());
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;

    host.send("send-2", &session, "again").await.unwrap();
    host.ask(permission("ask-3", "turn-2")).await;
    let withdrawn = Observation { cancelled_request_id: "ask-3".to_owned(), ..Default::default() };
    host.vendor.emit(withdrawn);
    assert_eq!(host.answered(3).await[2], Host::refused("ask-3"));

    host.ask(permission("ask-4", "turn-2")).await;
    host.data.vault.lock();
    assert_eq!(host.answered(4).await[3], Host::refused("ask-4"));
    assert!(host.approvals().pending().is_empty());
    // And nothing is asked while it stays locked.
    host.emit_request(permission("ask-5", "turn-2"));
    assert_eq!(host.answered(5).await[4], Host::refused("ask-5"));
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_ends_with_its_session_and_with_the_host() {
    let (host, session) = Host::working().await;
    host.ask(permission("ask-1", "turn-1")).await;
    host.service.close_command("close-1", &session).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    assert!(host.approvals().pending().is_empty());

    let second = host.service.start_command("start-2", "claude", host.target()).await.unwrap().session_id;
    host.send("send-2", &second, "hello").await.unwrap();
    host.ask(permission("ask-2", "turn-2")).await;
    host.service.close(Duration::from_secs(10)).await;
    assert_eq!(host.answered(2).await[1], Host::refused("ask-2"));
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

/// The answer was taken and is being recorded when the user stops the turn.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_taken_before_a_stop_never_reaches_the_vendor() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.allow_held_back(&ticket).await;
    host.service.interrupt_command("stop-1", &session).await.unwrap();
    host.snapshots.gate.release();
    let answers = host.answered(2).await;
    assert!(answers.contains(&Host::refused("ask-1")), "{answers:?}");
    assert!(answers.iter().all(|(_, allow, _)| !allow), "{answers:?}");
    host.stop().await;
}

/// The turn ends between the record of the answer and its delivery, and the session no longer
/// knows that it was stopped.
struct EndsOnRecord {
    approvals: Arc<Approvals>,
    session_id: String,
}

impl AnswerGate for EndsOnRecord {
    fn open(&self, _turn_id: &str) -> bool {
        true
    }

    fn record(&self, turn_id: String, _decided: Decided) -> BoxFuture<'_, bool> {
        async move {
            self.approvals.relay().cancel_turn(&self.session_id, &turn_id);
            true
        }
        .boxed()
    }

    fn mode_line(&self) -> BoxFuture<'_, OwnedMutexGuard<()>> {
        Arc::new(tokio::sync::Mutex::new(())).lock_owned().boxed()
    }

    fn record_mode(&self) -> BoxFuture<'_, ()> {
        async {}.boxed()
    }

    fn undelivered(&self) {}
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allow_of_a_turn_that_ended_meanwhile_never_reaches_the_vendor() {
    let (host, session) = Host::working().await;
    let gate = Arc::new(EndsOnRecord { approvals: Arc::clone(host.approvals()), session_id: session.clone() });
    host.approvals().relay().relay(Asking {
        session_id: session.clone(),
        workspace_id: host.data.workspace.clone(),
        turn_id: "turn-1".to_owned(),
        request: permission("ask-1", "turn-1"),
        session: Arc::clone(&host.service.live(&session).unwrap().session),
        gate,
    });
    let ticket = host.approvals().pending().remove(0);
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_and_a_request_asked_twice_shows_once() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(question("ask-1", false)).await;
    host.emit_request(question("ask-1", false));
    // Observations are taken in order: once the next one is shown, the duplicate was taken.
    host.ask(permission("ask-after", "turn-1")).await;
    assert_eq!(host.approvals().pending().len(), 2);
    assert!(host.vendor.decisions.lock().unwrap().is_empty());
    let given = Given { question_id: "q1".to_owned(), option_ids: vec!["blue".to_owned()], ..Default::default() };
    let answer = Reply { answers: vec![given], ..reply(&ticket, "answer-1", "answered", "") };
    host.approvals().answer(answer).await.unwrap();
    assert_eq!(host.answered(1).await, [("ask-1".to_owned(), true, false)]);
    assert_eq!(host.whole(0).answers["q1"], ["blue"]);
    let recorded = host.decisions_recorded(&session).await;
    assert!(host.sealed(&session, &recorded[0]).await.contains(r#""answers":{"q1":["blue"]}"#));
    // Asked again after it was answered: the user is asked again, nothing is replayed.
    let again = host.ask(question("ask-1", false)).await;
    assert_ne!(again.request_id, ticket.request_id);
    assert_eq!(host.vendor.decisions.lock().unwrap().len(), 1);
    host.stop().await;
}
