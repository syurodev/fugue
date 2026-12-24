//! The session principal's connection to `SessionToolService`: attach once, then list and call.

use std::path::Path;
use std::time::Duration;

use fugue_proto::generated::fugue::sessiontools::v1::{
    AttachRequest, AttachResponse, CallToolRequest, CallToolResponse, GetInstructionsRequest, GetInstructionsResponse, ListToolsRequest,
    ListToolsResponse, Tool,
};
use fugue_rpc::{CallError, RpcResult, UnixChannel};

use crate::token::SessionToken;

const ATTACH: &str = "/fugue.sessiontools.v1.SessionToolService/Attach";
const LIST_TOOLS: &str = "/fugue.sessiontools.v1.SessionToolService/ListTools";
const CALL_TOOL: &str = "/fugue.sessiontools.v1.SessionToolService/CallTool";
const GET_INSTRUCTIONS: &str = "/fugue.sessiontools.v1.SessionToolService/GetInstructions";

/// The most one answer of the host may hold.
const MAX_ANSWER_BYTES: usize = 32 << 20;
const ATTACH_TIMEOUT: Duration = Duration::from_secs(10);
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
const INSTRUCTIONS_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Session {
    channel: UnixChannel,
}

/// Why the bridge could not attach; `code` is safe to log.
pub struct AttachError {
    pub code: &'static str,
}

impl Session {
    pub async fn attach(socket: &Path, token: &SessionToken) -> Result<Self, AttachError> {
        let connected: RpcResult<UnixChannel> = UnixChannel::connect(socket, MAX_ANSWER_BYTES).await;
        let channel = connected.map_err(|err| AttachError { code: err.code().as_str() })?;
        let request = AttachRequest { session_token: token.reveal().to_owned(), ..Default::default() };
        channel.unary::<_, AttachResponse>(ATTACH, request, Some(ATTACH_TIMEOUT)).await.map_err(|err| AttachError { code: err.code })?;
        Ok(Self { channel })
    }

    pub async fn list_tools(&self) -> Result<Vec<Tool>, CallError> {
        let answer: ListToolsResponse = self.channel.unary(LIST_TOOLS, ListToolsRequest::default(), Some(LIST_TIMEOUT)).await?;
        Ok(answer.tools)
    }

    /// No time limit: the host answers once the user has decided.
    pub async fn call_tool(&self, name: String, arguments: Vec<u8>) -> Result<CallToolResponse, CallError> {
        let request = CallToolRequest { name, arguments, ..Default::default() };
        self.channel.unary(CALL_TOOL, request, None).await
    }

    pub async fn instructions(&self) -> Result<String, CallError> {
        let answer: GetInstructionsResponse =
            self.channel.unary(GET_INSTRUCTIONS, GetInstructionsRequest::default(), Some(INSTRUCTIONS_TIMEOUT)).await?;
        Ok(answer.instructions)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::Arc;

    use fugue_rpc::{BoundUnixServer, ConnectionHooks, ConnectionId, RpcRouter, ShutdownHandle, UnixServerBuilder};
    use tokio::net::UnixListener;

    use super::*;

    const SERVICE: &str = "fugue.sessiontools.v1.SessionToolService";
    /// Longer than every limit of the session, so only a missing limit reaches it.
    const NEVER: Duration = Duration::from_secs(600);

    fn private_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fgs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn token() -> SessionToken {
        SessionToken::from_env(Some("t".into())).unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn attaching_to_a_silent_socket_gives_up() {
        let dir = private_dir("silent");
        let socket = dir.join("s.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        let attached = tokio::time::timeout(NEVER, Session::attach(&socket, &token())).await;
        assert!(matches!(attached, Ok(Err(_))), "attach has no time limit");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A host that keeps its connections, so only the client's own time limits end a call.
    struct Leased;

    impl ConnectionHooks for Leased {
        fn is_leased(&self, _id: ConnectionId) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn listing_and_instructions_give_up_on_a_silent_host() {
        let dir = private_dir("hung");
        let socket = dir.join("s.sock");
        let config = UnixServerBuilder::new().socket_path(&socket).drain_timeout(Duration::from_millis(10)).build().unwrap();
        let bound = BoundUnixServer::bind(config).unwrap();
        let routes = RpcRouter::new()
            .route_unary(SERVICE, "Attach", |_, _: AttachRequest| async { Ok(AttachResponse::default()) })
            .route_unary(SERVICE, "ListTools", |_, _: ListToolsRequest| std::future::pending::<RpcResult<ListToolsResponse>>())
            .route_unary(SERVICE, "GetInstructions", |_, _: GetInstructionsRequest| {
                std::future::pending::<RpcResult<GetInstructionsResponse>>()
            });
        let (shutdown, seen) = ShutdownHandle::new();
        let server = tokio::spawn(async move { bound.serve(routes, seen, Arc::new(Leased)).await });
        let session = Session::attach(&socket, &token()).await.map_err(|err| err.code).unwrap();
        tokio::time::pause();
        let listed = tokio::time::timeout(NEVER, session.list_tools()).await;
        assert!(matches!(listed, Ok(Err(_))), "listing has no time limit");
        let read = tokio::time::timeout(NEVER, session.instructions()).await;
        assert!(matches!(read, Ok(Err(_))), "instructions have no time limit");
        shutdown.trigger(true);
        server.abort();
        fs::remove_dir_all(&dir).unwrap();
    }
}
