//! Fugue-owned RPC router and request context hiding `connectrpc::Router` from callers.

use std::future::Future;

use connectrpc::handler::{FnHandler, FnStreamingHandler};
use connectrpc::response::{RequestContext, Response, ServiceStream};
use connectrpc::Router;
use futures::StreamExt;

use crate::codec::RpcMessage;
use crate::error::RpcResult;
use crate::peer::{ConnMeta, ConnectionId, PeerCred};
use crate::stream::BoxEventStream;

/// Per-request metadata extracted from the authenticated Unix socket connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallContext {
    conn_id: Option<ConnectionId>,
    peer_cred: Option<PeerCred>,
}

impl CallContext {
    /// Constructs a context from the underlying ConnectRPC request context.
    pub(crate) fn from_connect(ctx: &RequestContext) -> Self {
        let meta = ctx.extensions().get::<ConnMeta>().copied();
        Self { conn_id: meta.map(|m| m.id), peer_cred: meta.map(|m| m.peer) }
    }

    /// Creates a synthetic call context for unit tests.
    pub const fn new(conn_id: Option<ConnectionId>, peer_cred: Option<PeerCred>) -> Self {
        Self { conn_id, peer_cred }
    }

    /// Returns the accepted connection identifier, if served over Unix socket transport.
    pub const fn conn_id(&self) -> Option<ConnectionId> {
        self.conn_id
    }

    /// Returns the kernel-verified peer credentials for the connection, if present.
    pub const fn peer_cred(&self) -> Option<PeerCred> {
        self.peer_cred
    }
}

/// Fugue-owned ConnectRPC router registering unary and server-streaming handlers.
pub struct RpcRouter {
    inner: Router,
}

impl Default for RpcRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl RpcRouter {
    /// Creates an empty router.
    pub fn new() -> Self {
        Self { inner: Router::new() }
    }

    /// Registers a unary RPC method at `<service>/<method>`.
    pub fn route_unary<Req, Res, F, Fut>(mut self, service: &str, method: &str, handler: F) -> Self
    where
        Req: RpcMessage,
        Res: RpcMessage,
        F: Fn(CallContext, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = RpcResult<Res>> + Send + 'static,
    {
        let wrapper = FnHandler::new(move |ctx: RequestContext, req: Req| {
            let call_ctx = CallContext::from_connect(&ctx);
            let fut = handler(call_ctx, req);
            async move {
                let res = fut.await.map_err(|e| e.into_connect_error())?;
                Ok(Response::new(res))
            }
        });
        self.inner = self.inner.route(service, method, wrapper);
        self
    }

    /// Registers a server-streaming RPC method at `<service>/<method>`.
    pub fn route_server_stream<Req, Res, F, Fut>(mut self, service: &str, method: &str, handler: F) -> Self
    where
        Req: RpcMessage,
        Res: RpcMessage,
        F: Fn(CallContext, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = RpcResult<BoxEventStream<Res>>> + Send + 'static,
    {
        let wrapper = FnStreamingHandler::new(move |ctx: RequestContext, req: Req| {
            let call_ctx = CallContext::from_connect(&ctx);
            let fut = handler(call_ctx, req);
            async move {
                let stream = fut.await.map_err(|e| e.into_connect_error())?;
                let mapped = stream.map(|item| item.map_err(|e| e.into_connect_error()));
                Ok(Response::new(Box::pin(mapped) as ServiceStream<Res>))
            }
        });
        self.inner = self.inner.route_server_stream(service, method, wrapper);
        self
    }

    /// Unwraps the underlying `connectrpc::Router` for serving inside `fugue-rpc`.
    pub(crate) fn into_inner(self) -> Router {
        self.inner
    }
}
