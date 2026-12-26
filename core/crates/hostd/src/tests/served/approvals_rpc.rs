//! Who may list and answer interaction requests.

use fugue_proto::generated::fugue::host::v1 as hostpb;

use super::{interactionpb as pb, Host, Setup};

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
