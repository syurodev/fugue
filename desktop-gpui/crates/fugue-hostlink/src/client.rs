//! The typed client of the link, over one `Link`: the handshake (`Hello`, then `HostStatus`),
//! two generic helpers (`unary`, `stream`) over a method descriptor, and thin wrappers for the methods the
//! app calls (a module's wrappers sit in its own file, as `accounts.rs` does). A wrapper names a descriptor from
//! `methods.rs` and never a path string, and the allowlist in `allowlist.rs` refuses a method without a row.

use std::path::Path;

use super::discovery;
use super::error::LinkError;
use super::methods::{
    Stream, Unary, HELLO_RPC, HOST_STATUS_RPC, LIST_SESSION_TREE_RPC, LIST_WORKSPACES_RPC, SUBSCRIBE_RPC, TRANSCRIPT_PAGE_RPC,
};
use super::pb::host::{ClientKind, EventCursor, HelloRequest, HostStatusRequest, HostStatusResponse, SubscribeRequest, SubscribeResponse};
use super::pb::transcript::TranscriptPageRequest;
use super::pb::workspace::ListWorkspacesRequest;
use super::router::Cursor;
use super::session_tree::{SessionTree, TreeRequest};
use super::transport::{Link, ServerStream};
use super::{Entry, Workspace};

const CLIENT_NAME: &str = "fugue-desktop-gpui";
const API_VERSION: &str = "v1";
/// The host caps a page at 500; the Electron renderer asks for 200.
pub const PAGE_LIMIT: u32 = 200;

#[derive(Clone)]
pub struct HostClient {
    link: Link,
}

pub struct Handshake {
    pub host_version: String,
}

pub struct Page {
    pub entries: Vec<Entry>,
    pub has_more: bool,
}

impl HostClient {
    /// Discovery, trust checks, dial, `Hello`, `HostStatus`. A host that speaks no common version is
    /// `VersionMismatch`.
    pub async fn connect() -> Result<(Self, Handshake), LinkError> {
        Self::connect_as(ClientKind::App).await
    }

    /// `connect` with another client kind: the background lease says `AppBackground` (FUG-398).
    pub(crate) async fn connect_as(kind: ClientKind) -> Result<(Self, Handshake), LinkError> {
        let socket = discovery::socket_path(&discovery::data_dir()?)?;
        Self::connect_to(&socket, kind).await
    }

    async fn connect_to(socket: &Path, kind: ClientKind) -> Result<(Self, Handshake), LinkError> {
        let client = Self { link: Link::connect(socket).await? };
        let hello = client
            .unary(
                &HELLO_RPC,
                &HelloRequest {
                    client_name: CLIENT_NAME.to_owned(),
                    client_version: env!("CARGO_PKG_VERSION").to_owned(),
                    supported_api_versions: vec![API_VERSION.to_owned()],
                    client_kind: kind as i32,
                },
            )
            .await?;
        if hello.api_version != API_VERSION {
            return Err(LinkError::VersionMismatch { host_versions: vec![hello.api_version] });
        }
        // The status confirms the lease is live; the host rejects it on a connection it never helloed.
        let status: HostStatusResponse = client.unary(&HOST_STATUS_RPC, &HostStatusRequest {}).await?;
        let host_version = if status.host_version.is_empty() { hello.host_version } else { status.host_version };
        Ok((client, Handshake { host_version }))
    }

    pub async fn closed(&self) {
        self.link.closed().await;
    }

    /// A unary call: the gate checks the method and the request size, then the answer is decoded.
    pub async fn unary<Req: prost::Message, Res: prost::Message + Default>(
        &self,
        method: &Unary<Req, Res>,
        request: &Req,
    ) -> Result<Res, LinkError> {
        self.link.unary(method, request).await
    }

    /// A server stream. Dropping the stream cancels it on the wire.
    pub async fn stream<Req: prost::Message, Res: prost::Message + Default>(
        &self,
        method: &Stream<Req, Res>,
        request: &Req,
    ) -> Result<ServerStream<Res>, LinkError> {
        self.link.server_stream(method, request).await
    }

    /// One workspace's sidebar: the host groups, folds, pages and filters it (FUG-392).
    pub async fn session_tree(&self, request: TreeRequest) -> Result<SessionTree, LinkError> {
        Ok(self.unary(&LIST_SESSION_TREE_RPC, &request.into_pb()).await?.into())
    }

    /// The workspaces' names, which the sidebar groups sessions under.
    pub async fn list_workspaces(&self) -> Result<Vec<Workspace>, LinkError> {
        let response = self.unary(&LIST_WORKSPACES_RPC, &ListWorkspacesRequest {}).await?;
        Ok(response.workspaces.into_iter().map(|w| Workspace { id: w.id, name: w.name }).collect())
    }

    /// One keyset page, newest first. `before_sequence` 0 asks for the newest page.
    pub async fn transcript_page(&self, session_id: &str, before_sequence: u64) -> Result<Page, LinkError> {
        let request = TranscriptPageRequest {
            session_id: session_id.to_owned(),
            before_sequence: i64::try_from(before_sequence).map_err(|_| LinkError::Protocol("a sequence does not fit"))?,
            limit: PAGE_LIMIT,
        };
        let response = self.unary(&TRANSCRIPT_PAGE_RPC, &request).await?;
        Ok(Page { entries: response.entries.into_iter().map(Entry::from).collect(), has_more: response.has_more })
    }

    /// A subscription to a topic: from its snapshot with no cursor, else resumed after the cursor.
    pub async fn subscribe(&self, topic: &str, cursor: Option<&Cursor>) -> Result<ServerStream<SubscribeResponse>, LinkError> {
        let cursor =
            cursor.map(|c| EventCursor { topic: topic.to_owned(), incarnation_id: c.incarnation_id.clone(), sequence: c.sequence });
        self.stream(&SUBSCRIBE_RPC, &SubscribeRequest { topic: topic.to_owned(), cursor }).await
    }
}
