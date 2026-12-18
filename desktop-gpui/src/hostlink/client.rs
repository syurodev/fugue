//! The typed calls of the read-only client, over one `Link`: the handshake (`Hello`, then `HostStatus`),
//! the session list, transcript pages and topic subscriptions. No write RPC exists here, and the
//! allowlist in `allowlist.rs` would refuse one anyway.

use std::path::Path;

use super::allowlist::{HELLO, HOST_STATUS, LIST_SESSIONS, LIST_WORKSPACES, SUBSCRIBE, TRANSCRIPT_PAGE};
use super::discovery;
use super::error::LinkError;
use super::pb::host::{
    ClientKind, HelloRequest, HelloResponse, HostStatusRequest, HostStatusResponse, SubscribeRequest, SubscribeResponse,
};
use super::pb::transcript::{TranscriptPageRequest, TranscriptPageResponse};
use super::pb::vendors::{ListSessionsRequest, ListSessionsResponse, VendorSession};
use super::pb::workspace::{ListWorkspacesRequest, ListWorkspacesResponse};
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
        let socket = discovery::socket_path(&discovery::data_dir()?)?;
        Self::connect_to(&socket).await
    }

    async fn connect_to(socket: &Path) -> Result<(Self, Handshake), LinkError> {
        let client = Self { link: Link::connect(socket).await? };
        let hello: HelloResponse = client
            .link
            .unary(
                HELLO,
                &HelloRequest {
                    client_name: CLIENT_NAME.to_owned(),
                    client_version: env!("CARGO_PKG_VERSION").to_owned(),
                    supported_api_versions: vec![API_VERSION.to_owned()],
                    client_kind: ClientKind::App as i32,
                },
            )
            .await?;
        if hello.api_version != API_VERSION {
            return Err(LinkError::VersionMismatch { host_versions: vec![hello.api_version] });
        }
        // The status confirms the lease is live; the host rejects it on a connection it never helloed.
        let status: HostStatusResponse = client.link.unary(HOST_STATUS, &HostStatusRequest {}).await?;
        let host_version = if status.host_version.is_empty() { hello.host_version } else { status.host_version };
        Ok((client, Handshake { host_version }))
    }

    pub async fn closed(&self) {
        self.link.closed().await;
    }

    pub async fn list_sessions(&self) -> Result<Vec<VendorSession>, LinkError> {
        let response: ListSessionsResponse = self.link.unary(LIST_SESSIONS, &ListSessionsRequest {}).await?;
        Ok(response.sessions)
    }

    /// The workspaces' names, which the sidebar groups sessions under.
    pub async fn list_workspaces(&self) -> Result<Vec<Workspace>, LinkError> {
        let response: ListWorkspacesResponse = self.link.unary(LIST_WORKSPACES, &ListWorkspacesRequest {}).await?;
        Ok(response.workspaces.into_iter().map(|w| Workspace { id: w.id, name: w.name }).collect())
    }

    /// One keyset page, newest first. `before_sequence` 0 asks for the newest page.
    pub async fn transcript_page(&self, session_id: &str, before_sequence: u64) -> Result<Page, LinkError> {
        let request = TranscriptPageRequest {
            session_id: session_id.to_owned(),
            before_sequence: i64::try_from(before_sequence).map_err(|_| LinkError::Protocol("a sequence does not fit"))?,
            limit: PAGE_LIMIT,
        };
        let response: TranscriptPageResponse = self.link.unary(TRANSCRIPT_PAGE, &request).await?;
        Ok(Page { entries: response.entries.into_iter().map(Entry::from).collect(), has_more: response.has_more })
    }

    /// A subscription starting from the topic's snapshot (no cursor).
    pub async fn subscribe(&self, topic: &str) -> Result<ServerStream<SubscribeResponse>, LinkError> {
        self.link.server_stream(SUBSCRIBE, &SubscribeRequest { topic: topic.to_owned(), cursor: None }).await
    }
}
