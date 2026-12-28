//! Who may ask for a waiting message to be taken at once: the app client, and no other kind.

use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::*;

async fn refusal(client: &Client) -> (&'static str, Option<String>) {
    let request = pb::SendWaitingNowRequest {
        command_id: "press-1".to_owned(),
        session_id: "no-such-session".to_owned(),
        item_id: "no-such-item".to_owned(),
        ..Default::default()
    };
    let procedure = "/fugue.vendors.v1.VendorService/SendWaitingNow";
    let answer = client.0.unary::<_, pb::SendWaitingNowResponse>(procedure, request, Some(DEADLINE)).await;
    let refused = answer.unwrap_err();
    (refused.code, refused.host_message)
}

#[tokio::test]
async fn only_the_app_may_send_a_waiting_message_now() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let denied = ("permission_denied", Some("only the app client may send a waiting message now".to_owned()));
    for kind in [hostpb::ClientKind::CLIENT_KIND_CLI, hostpb::ClientKind::CLIENT_KIND_TUI, hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND] {
        assert_eq!(refusal(&host.client(kind).await).await, denied);
    }
    assert_eq!(refusal(&host.connect().await).await.0, "permission_denied");
    // The app is let through to the service, which knows no such session.
    assert_ne!(refusal(&app).await.0, "permission_denied");
    host.stop().await;
}
