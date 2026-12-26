//! The session tool service over the real socket, with the peer the kernel reports.

use fugue_proto::generated::fugue::sessiontools::v1 as pb;

use super::*;

macro_rules! session_calls {
    ($($method:ident($request:ident) -> $response:ident = $procedure:literal;)+) => {
        impl Client {
            $(async fn $method(&self, request: pb::$request) -> Result<pb::$response, CallError> {
                self.0.unary(concat!("/fugue.sessiontools.v1.SessionToolService/", $procedure), request, Some(DEADLINE)).await
            })+
        }
    };
}

session_calls! {
    attach(AttachRequest) -> AttachResponse = "Attach";
    list_tools(ListToolsRequest) -> ListToolsResponse = "ListTools";
    call_tool(CallToolRequest) -> CallToolResponse = "CallTool";
    // Streamed in the contract: asked as a unary call only to see that nothing serves it.
    heavy_slot(AcquireHeavySlotRequest) -> AcquireHeavySlotResponse = "AcquireHeavySlot";
}

fn attaching(token: &str) -> pb::AttachRequest {
    pb::AttachRequest { session_token: token.to_owned(), ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_token_from_a_process_outside_its_session_attaches_nothing() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let (token, _grant) = host.core.vendors.tokens().mint("session-1", "assistant", "w").unwrap();
    let outsider = host.connect().await;
    let refused = outsider.attach(attaching(token.reveal())).await.unwrap_err();
    assert_eq!((refused.code, refused.host_message.as_deref()), ("permission_denied", Some("the session token is not valid")));
    assert!(!host.log().contains(token.reveal()));
    // Nor is a leased client a session.
    let listed = app.list_tools(pb::ListToolsRequest::default()).await.unwrap_err();
    assert_eq!(listed.code, "permission_denied");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_may_be_larger_than_the_host_default_and_no_larger_than_512_kib() {
    let host = Host::start(Setup::default()).await;
    let call_of = |bytes: usize| pb::CallToolRequest { name: "t".to_owned(), arguments: vec![b' '; bytes], ..Default::default() };
    for (bytes, code) in [(400 << 10, "permission_denied"), (600 << 10, "resource_exhausted")] {
        let client = host.connect().await;
        let refused = client.call_tool(call_of(bytes)).await.unwrap_err();
        assert_eq!(refused.code, code, "{bytes} bytes");
    }
    let client = host.connect().await;
    let refused = client.attach(attaching(&"a".repeat(100 << 10))).await.unwrap_err();
    assert_eq!(refused.code, "resource_exhausted", "the large limit is CallTool's alone");
    let client = host.connect().await;
    let slot = client.heavy_slot(pb::AcquireHeavySlotRequest::default()).await;
    assert_eq!(slot.unwrap_err().code, "unimplemented");
    host.stop().await;
}
