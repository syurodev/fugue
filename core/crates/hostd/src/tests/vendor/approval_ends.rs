//! What ends a request from the host's side: a close, a lock, a changed policy, a deadline and a
//! journal that cannot be written.

use std::time::SystemTime;

use fugue_interaction::{Binding, Kind, Outcome, Spec};
use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::OwnedMutexGuard;

use super::approvals::{permission, reply};
use super::*;
use crate::events::Cursor;
use crate::services::interaction::policy_hook;
use crate::services::vendor::{AnswerGate, Asking, Decided};

const TOPIC: &str = "interaction";

/// The kind of the next event of the topic.
async fn told(topic: &mut crate::events::Subscription) -> &'static str {
    let event = tokio::time::timeout(Duration::from_secs(30), topic.next()).await;
    event.unwrap().unwrap().kind
}

#[tokio::test(flavor = "multi_thread")]
async fn a_close_while_the_answer_waits_for_the_write_holds_it_back() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.vendor.answer_gate.hold();
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    host.vendor.answer_gate.entered.notified().await;
    host.vendor.close_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let closing = tokio::spawn(async move { service.close_command("close-1", &id).await });
    host.vendor.close_gate.entered.notified().await;
    host.vendor.answer_gate.release();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.vendor.close_gate.release();
    closing.await.unwrap().unwrap();
    host.stop().await;
}

/// A request ends with its turn too; a grant given to the session only with the session.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_closes_ends_what_it_asked_and_what_it_was_granted() {
    let (host, session) = Host::working().await;
    let owner = host.approvals().owner();
    let of_session = |attempt: &str| {
        let mut spec = check(attempt, None);
        spec.binding.session_id.clone_from(&session);
        spec
    };
    let (granted, _) = owner.ensure(of_session("a1")).unwrap();
    host.approvals().answer(reply(&granted, "grant-1", "allowed_session", "")).await.unwrap();
    assert!(owner.ensure(of_session("a2")).unwrap().0.resolution.is_some(), "no grant was given");
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.service.close_command("close-1", &session).await.unwrap();
    assert!(owner.ensure(of_session("a3")).unwrap().0.resolution.is_none(), "the grant outlived the session");
    let late = host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap_err();
    assert_eq!(late.code(), Code::InteractionNotFound);
    host.stop().await;
}

/// The journal refuses the decision.
struct Unrecorded;

impl AnswerGate for Unrecorded {
    fn open(&self, _turn_id: &str) -> bool {
        true
    }

    fn record(&self, _turn_id: String, _decided: Decided) -> BoxFuture<'_, bool> {
        async { false }.boxed()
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
async fn a_decision_that_could_not_be_recorded_is_not_delivered() {
    let (host, session) = Host::working().await;
    host.approvals().relay().relay(Asking {
        session_id: session.clone(),
        workspace_id: host.data.workspace.clone(),
        turn_id: "turn-1".to_owned(),
        request: permission("ask-1", "turn-1"),
        session: Arc::clone(&host.service.live(&session).unwrap().session),
        gate: Arc::new(Unrecorded),
    });
    let ticket = host.approvals().pending().remove(0);
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(host.answered(1).await, [Host::refused("ask-1")]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_asked_or_kept_while_the_vault_is_locked_and_a_lock_clears_the_topic() {
    let (host, _session) = Host::working().await;
    let mut topic = host.hub.subscribe(TOPIC, None).await.unwrap();
    let (_, before) = topic.take_snapshot().unwrap();
    host.ask(permission("ask-1", "turn-1")).await;
    host.data.vault.lock();
    // What the topic kept is gone: a client that resumes from before gets a snapshot.
    let cursor = Cursor { topic: TOPIC, incarnation: host.hub.incarnation(), sequence: before };
    assert!(host.hub.subscribe(TOPIC, Some(cursor)).await.unwrap().take_snapshot().is_some());
    let mut topic = host.hub.subscribe(TOPIC, None).await.unwrap();
    host.emit_request(permission("ask-2", "turn-1"));
    // In either order: the one the lock ended and this one.
    assert!(host.answered(2).await.contains(&Host::refused("ask-2")));
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.ask(permission("ask-3", "turn-1")).await;
    // Nothing was made of the one asked while locked: the next news is of the one after it.
    assert_eq!(told(&mut topic).await, "requested");
    host.stop().await;
}

/// A check of one of Fugue's own tools, which nothing serves yet.
fn check(attempt: &str, expires_at: Option<SystemTime>) -> Spec {
    Spec {
        operation_id: format!("native:inv:{attempt}:1"),
        kind: Kind::Confirm,
        summary: "Run a command".to_owned(),
        offers: vec![Outcome::AllowedOnce, Outcome::AllowedSession],
        binding: Binding {
            session_id: "s1".to_owned(),
            workspace_id: "w1".to_owned(),
            invocation_id: "inv".to_owned(),
            attempt_id: attempt.to_owned(),
            check_generation: 1,
            tool_name: "fugue_secret_run".to_owned(),
            grant_scope_key: "secret:a".to_owned(),
            args_digest: "d1".to_owned(),
            target_revision: "r1".to_owned(),
            ..Binding::default()
        },
        expires_at,
        ..Spec::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_policy_ends_the_grant_given_under_it() {
    let (host, _session) = Host::working().await;
    let owner = host.approvals().owner();
    let (first, _) = owner.ensure(check("a1", None)).unwrap();
    host.approvals().answer(reply(&first, "answer-1", "allowed_session", "")).await.unwrap();
    assert!(owner.ensure(check("a2", None)).unwrap().0.resolution.is_some(), "no grant was given");
    policy_hook(host.approvals())("w1");
    assert!(owner.ensure(check("a3", None)).unwrap().0.resolution.is_none());
    host.stop().await;
}

/// The timer sleeps with nothing to wait for: only the news of the request can wake it.
#[tokio::test(flavor = "multi_thread")]
async fn the_timer_hears_of_a_request_with_a_deadline() {
    let (host, _session) = Host::working().await;
    let mut topic = host.hub.subscribe(TOPIC, None).await.unwrap();
    // A deadline needs the real clock here; it is as short as a request may be opened with.
    let soon = SystemTime::now() + Duration::from_millis(200);
    host.approvals().owner().ensure(check("a1", Some(soon))).unwrap();
    assert_eq!(told(&mut topic).await, "requested");
    assert_eq!(told(&mut topic).await, "resolved");
    assert!(host.approvals().pending().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_forgets_which_answers_were_taken() {
    let (host, _session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    host.data.vault.lock();
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    // Judged again, not answered from the memory: the request is gone.
    assert!(host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.is_err());
    host.stop().await;
}

/// The pending count and second line of the session's row, and the sequence they are of.
async fn counted(host: &Host, session: &str) -> (u32, String, u64) {
    let request = pb::ListSessionTreeRequest { workspace_id: host.data.workspace.clone(), ..Default::default() };
    let tree = host.service.session_tree(host.approvals().as_ref(), request).await.unwrap();
    let mut rows = tree.open.iter().filter_map(|node| node.session.as_option());
    let row = rows.find(|row| row.session_id == session).unwrap();
    (row.pending_count, row.status_line.clone(), tree.interaction_sequence)
}

/// The tree counts a waiting request on its session, until it is answered or the vault locks. Each
/// change is an event of the `interaction` topic, on which its readers ask again.
#[tokio::test(flavor = "multi_thread")]
async fn the_tree_counts_a_request_while_it_waits() {
    let (host, session) = Host::working().await;
    let mut topic = host.hub.subscribe(TOPIC, None).await.unwrap();
    assert!(matches!(counted(&host, &session).await, (0, _, 0)));

    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    assert_eq!(told(&mut topic).await, "requested");
    assert_eq!(counted(&host, &session).await, (1, "needs you \u{b7} 1 request".to_owned(), 1));

    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    assert_eq!(told(&mut topic).await, "resolved");
    assert!(matches!(counted(&host, &session).await, (0, _, 2)));
    // Until the vendor has it, a lock would still take the answer back and say so.
    host.answered(1).await;

    host.ask(permission("ask-2", "turn-1")).await;
    assert_eq!(told(&mut topic).await, "requested");
    host.data.vault.lock();
    assert_eq!(told(&mut topic).await, "resolved");
    assert!(matches!(counted(&host, &session).await, (0, _, 4)));
    host.stop().await;
}
