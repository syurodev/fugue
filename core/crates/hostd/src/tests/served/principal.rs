//! The session principal against every RPC the host routes, and the end of its connections. The
//! port of `localRPCs` of the Go host's `session_test.go`, with the streaming methods as well.

use fugue_rpc::ConnectionId;
use tokio::net::UnixStream;

use super::callers::{either_way, exchange};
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

#[tokio::test(flavor = "multi_thread")]
async fn every_client_rpc_refuses_an_attached_session() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let procedures: Vec<&String> = host.procedures.iter().filter(|procedure| !procedure.starts_with(SESSION_TOOLS)).collect();
    let work_items = procedures.iter().filter(|procedure| procedure.starts_with("fugue.workitems.v1.WorkItemService/"));
    assert_eq!(work_items.count(), 12, "{procedures:#?}");
    let (mut conn, mut streams, mut served) = (0, 0, Vec::new());
    for listing in ["ListVendorModels", "ListCommands"] {
        assert!(procedures.iter().any(|procedure| **procedure == format!("fugue.vendors.v1.VendorService/{listing}")), "{listing}");
    }
    let mut call = |procedure: String, content_type: &'static str, body: Vec<u8>| {
        conn += 1;
        let (host, conn) = (&host, conn);
        async move {
            let mut stream = UnixStream::connect(&host.socket).await.unwrap();
            let _grant = attach(host, conn).await;
            exchange(&mut stream, &procedure, content_type, &body).await
        }
    };
    for procedure in &procedures {
        let (answer, streamed) = either_way(|content_type, body| call((*procedure).clone(), content_type, body)).await;
        streams += usize::from(streamed);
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
