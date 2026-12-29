//! Who may list and answer interaction requests.

use std::sync::Arc;
use std::time::Duration;

use fugue_interaction::{Binding, Kind, Outcome, Spec};
use fugue_proto::generated::fugue::host::v1 as hostpb;
use serde_json::json;

use super::{interactionpb as pb, until, Host, Setup};
use crate::services::interaction::Answer;

fn answer(incarnation: &str) -> pb::AnswerRequest {
    pb::AnswerRequest {
        command_id: "answer-1".to_owned(),
        incarnation: incarnation.to_owned(),
        request_id: "request-1".to_owned(),
        outcome: "denied".to_owned(),
        ..Default::default()
    }
}

#[tokio::test]
async fn only_the_desktop_app_lists_and_answers() {
    let host = Host::start(Setup::default()).await;
    let incarnation = host.core.hub.incarnation().to_string();
    let others = [
        host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await,
        host.client(hostpb::ClientKind::CLIENT_KIND_TUI).await,
        host.client(hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND).await,
        // No Hello at all.
        host.connect().await,
    ];
    for client in &others {
        let listed = client.list_pending(pb::ListPendingRequest::default()).await.unwrap_err();
        assert_eq!(listed.code, "permission_denied");
        let answered = client.answer(answer(&incarnation)).await.unwrap_err();
        assert_eq!(answered.code, "permission_denied");
    }
    let app = host.app().await;
    assert!(app.list_pending(pb::ListPendingRequest::default()).await.unwrap().requests.is_empty());
    let unknown = app.answer(answer(&incarnation)).await.unwrap_err();
    assert_eq!(unknown.code, "not_found", "{unknown:?}");
    host.stop().await;
}

/// A request that waits for the user is listed with its card and is in the topic's snapshot,
/// and the answer of the app reaches the one who asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_pending_request_is_listed_with_its_card_and_answered() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let binding = Binding {
        session_id: "s1".to_owned(),
        workspace_id: "w1".to_owned(),
        invocation_id: "inv".to_owned(),
        attempt_id: "a1".to_owned(),
        check_generation: 1,
        tool_name: "fugue_secret_run".to_owned(),
        grant_scope_key: "secret:a".to_owned(),
        args_digest: "d1".to_owned(),
        target_revision: "r1".to_owned(),
        ..Binding::default()
    };
    let spec = Spec {
        operation_id: "native:inv:a1:1".to_owned(),
        kind: Kind::Confirm,
        summary: "Run a command".to_owned(),
        offers: vec![Outcome::AllowedOnce, Outcome::AllowedSession],
        binding,
        ..Spec::default()
    };
    let approvals = Arc::clone(&host.core.approvals);
    let asking = tokio::spawn(async move { approvals.confirm(spec, Duration::from_secs(600)).await });
    until("the request", || !host.core.approvals.pending().is_empty()).await;

    let listed = app.list_pending(pb::ListPendingRequest::default()).await.unwrap().requests;
    let [card] = listed.as_slice() else { panic!("{listed:?}") };
    assert!(!card.request_id.is_empty());
    assert_eq!(card.incarnation, host.core.hub.incarnation());
    assert_eq!((card.session_id.as_str(), card.tool.as_str(), card.kind.as_str()), ("s1", "fugue_secret_run", "confirm"));
    assert_eq!(card.summary, "Run a command");
    assert_eq!(card.offered_outcomes, ["allowed_once", "allowed_session", "denied"]);
    let shown = &card.card;
    assert_eq!((shown.title.as_str(), shown.heading.as_str()), ("fugue_secret_run", "Approval required"));
    assert_eq!(shown.actions.iter().map(|action| action.id.as_str()).collect::<Vec<_>>(), ["allow_once", "allow_session", "deny"]);

    let stream = super::topics::subscribe(&host, r#"{"topic":"interaction"}"#).await;
    let answer = pb::AnswerRequest {
        command_id: "a".to_owned(),
        incarnation: card.incarnation.clone(),
        request_id: card.request_id.clone(),
        outcome: "allowed_once".to_owned(),
        ..Default::default()
    };
    let answered = app.answer(answer).await.unwrap();
    assert_eq!((answered.request_id.as_str(), answered.outcome.as_str()), (card.request_id.as_str(), "allowed_once"));
    assert!(matches!(asking.await.unwrap(), Ok(Answer::Allowed)));
    assert!(app.list_pending(pb::ListPendingRequest::default()).await.unwrap().requests.is_empty());
    let drain = hostpb::ShutdownRequest { command_id: "s".to_owned(), ..Default::default() };
    let path = "/fugue.host.v1.HostService/Shutdown";
    app.0.unary::<_, hostpb::ShutdownResponse>(path, drain, Some(super::DEADLINE)).await.unwrap();

    let messages = super::topics::messages(stream).await;
    let waiting = json!([{
        "request_id": card.request_id, "incarnation": card.incarnation, "session_id": "s1", "workspace_id": "w1",
        "tool": "fugue_secret_run", "kind": "confirm", "risk": "", "env_tag": "", "summary": "Run a command",
        "offered_outcomes": ["allowed_once", "allowed_session", "denied"],
    }]);
    assert_eq!(super::topics::decoded(&messages[0]["snapshot"]["state"]), waiting);
    assert_eq!(messages[1]["event"]["type"], "resolved");
    let resolved = json!({ "request_id": card.request_id, "outcome": "allowed_once" });
    assert_eq!(super::topics::decoded(&messages[1]["event"]["payload"]), resolved);
    assert_eq!(messages[2], json!({ "end": {} }));
    assert_eq!(messages.len(), 3);
    host.stop().await;
}
