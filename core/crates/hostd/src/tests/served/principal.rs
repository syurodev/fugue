//! The session principal against every RPC the host routes, and the end of its connections. The
//! port of `localRPCs` of the Go host's `session_test.go`, with the streaming methods as well.

use fugue_rpc::ConnectionId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use super::*;
use crate::services::sessiontools::TokenGrant;

const SESSION_TOOLS: &str = "fugue.sessiontools.v1.SessionToolService/";

/// Makes connection `conn` the session principal of a session of its own.
async fn attach(host: &Host, conn: u64) -> TokenGrant {
    let tokens = host.core.vendors.tokens();
    let (token, grant) = tokens.mint("session-1", "assistant", "w").unwrap();
    let binding = tokens.verify(&token).unwrap();
    // The server accepts it in its own time.
    until("the connection was not accepted", || {
        let revoked = tokens.revocation(&binding).unwrap();
        host.core.state.attach_session(ConnectionId(conn), binding.clone(), revoked).is_ok()
    })
    .await;
    grant
}

/// The whole answer to one request with an empty message, sent as `content_type`.
async fn answered(stream: &mut UnixStream, procedure: &str, content_type: &str, body: &[u8]) -> String {
    let head = format!(
        "POST /{procedure} HTTP/1.1\r\nhost: fugue\r\nconnection: close\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(&[head.as_bytes(), body].concat()).await.unwrap();
    let mut answer = Vec::new();
    let read = tokio::time::timeout(DEADLINE, stream.read_to_end(&mut answer)).await;
    assert!(matches!(read, Ok(Ok(_))), "{procedure} was not answered");
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_client_rpc_refuses_an_attached_session() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let procedures: Vec<&String> = host.procedures.iter().filter(|procedure| !procedure.starts_with(SESSION_TOOLS)).collect();
    let work_items = procedures.iter().filter(|procedure| procedure.starts_with("fugue.workitems.v1.WorkItemService/"));
    assert_eq!(work_items.count(), 11, "{procedures:#?}");
    let (mut conn, mut streams, mut served) = (0, 0, Vec::new());
    for listing in ["ListVendorModels", "ListCommands"] {
        assert!(procedures.iter().any(|procedure| **procedure == format!("fugue.vendors.v1.VendorService/{listing}")), "{listing}");
    }
    let mut call = |procedure: String, content_type: &'static str, body: &'static [u8]| {
        conn += 1;
        let (host, conn) = (&host, conn);
        async move {
            let mut stream = UnixStream::connect(&host.socket).await.unwrap();
            let _grant = attach(host, conn).await;
            answered(&mut stream, &procedure, content_type, body).await
        }
    };
    for procedure in &procedures {
        let mut answer = call((*procedure).clone(), "application/json", b"{}").await;
        // A streaming method is not found under a unary content type: asked again as a stream.
        if answer.starts_with("HTTP/1.1 501") {
            streams += 1;
            answer = call((*procedure).clone(), "application/connect+json", b"\0\0\0\0\x02{}").await;
        }
        if !answer.contains(r#""code":"permission_denied""#) {
            served.push(format!("{procedure}: {answer}"));
        }
    }
    assert!(served.is_empty(), "not refused to a session: {served:#?}");
    // Not vacuous: the list is the router's own, with both kinds in it.
    assert!(procedures.len() > 80 && streams >= 2, "{} methods, {streams} streaming", procedures.len());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_connection_is_closed_with_its_token() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let client = host.connect().await;
    // Nothing tells a client that it was accepted: a first call does.
    let _ = client
        .0
        .unary::<_, hostpb::HostStatusResponse>(
            "/fugue.host.v1.HostService/HostStatus",
            hostpb::HostStatusRequest::default(),
            Some(DEADLINE),
        )
        .await;
    let grant = attach(&host, 1).await;
    assert!(host.core.state.is_kept(ConnectionId(1)));
    drop(grant);
    until("the connection outlived its token", || !host.core.state.is_kept(ConnectionId(1))).await;
    host.stop().await;
}

/// The host under test has no bridge beside it: it says so at its start, and only then.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_without_a_bridge_warns_exactly_once() {
    let host = Host::start(Setup::default()).await;
    assert_eq!(host.log().matches("fugue-mcp-bridge is not beside this host").count(), 1, "{}", host.log());
    host.stop().await;
}
