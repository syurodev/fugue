//! The bytes of a message's image are for the desktop app alone.

use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_rpc::CallError;

use super::*;

#[tokio::test]
async fn only_the_app_reads_the_bytes_of_an_attachment() {
    let host = Host::start(Setup { keyring: true, ..Default::default() }).await;
    let kinds = [
        (hostpb::ClientKind::CLIENT_KIND_APP, "not_found"),
        (hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND, "permission_denied"),
        (hostpb::ClientKind::CLIENT_KIND_CLI, "permission_denied"),
        (hostpb::ClientKind::CLIENT_KIND_TUI, "permission_denied"),
    ];
    for (kind, code) in kinds {
        let client = host.client(kind).await;
        assert_eq!(read(&client).await, code, "{kind:?}");
    }
    let unannounced = host.connect().await;
    assert_eq!(read(&unannounced).await, "permission_denied");
    host.stop().await;
}

/// The code of one call; the app gets as far as looking the session up.
async fn read(client: &Client) -> &'static str {
    let request = pb::ReadMessageAttachmentRequest { session_id: "nobody".to_owned(), item_id: "nothing".to_owned(), ..Default::default() };
    let answer: Result<pb::ReadMessageAttachmentResponse, CallError> =
        client.0.unary("/fugue.transcript.v1.TranscriptService/ReadMessageAttachment", request, Some(DEADLINE)).await;
    answer.err().map_or("ok", |err| err.code)
}
