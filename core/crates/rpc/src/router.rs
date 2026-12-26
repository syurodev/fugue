//! Fugue-owned RPC router and request context hiding `connectrpc::Router` from callers.

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use connectrpc::handler::{FnHandler, FnStreamingHandler};
use connectrpc::response::{RequestContext, Response, ServiceStream};
use connectrpc::{ConnectRpcService, Limits, Router};
use futures::{FutureExt, StreamExt};

use crate::codec::RpcMessage;
use crate::error::{ErrorCode, RpcError, RpcResult};
use crate::peer::{ConnMeta, ConnectionId, PeerCred};
use crate::stream::BoxEventStream;

fn panicked() -> RpcError {
    RpcError::new(ErrorCode::Internal, "internal error")
}

/// Turns a panic in a handler into an `internal` error instead of a reset stream or connection.
async fn contain_panic<T>(handler: impl Future<Output = RpcResult<T>>) -> RpcResult<T> {
    AssertUnwindSafe(handler).catch_unwind().await.unwrap_or_else(|_| Err(panicked()))
}

/// Accepts bytes up to `left` and fails past it, so measuring stops at the limit.
struct Budget {
    left: usize,
}

impl std::io::Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.left = self.left.checked_sub(bytes.len()).ok_or(std::io::ErrorKind::FileTooLarge)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Whether `message`, in the codec of the call, is at most `max` bytes.
fn fits<Res: RpcMessage>(message: &Res, json: bool, max: usize) -> bool {
    if json {
        serde_json::to_writer(Budget { left: max }, message).is_ok()
    } else {
        message.try_encoded_len().is_ok_and(|len| len as usize <= max)
    }
}

/// Whether a content type names the JSON codec: its media type does, a parameter does not.
fn is_json(content_type: &str) -> bool {
    let media = content_type.split(';').next().unwrap_or_default().trim();
    media.to_ascii_lowercase().ends_with("json")
}

/// The handler's stream, ended and dropped at its first error: an oversize message or a panic.
fn bounded_stream<Res: RpcMessage>(stream: BoxEventStream<Res>, json: bool, max_send_bytes: usize) -> BoxEventStream<Res> {
    Box::pin(futures::stream::unfold(Some(stream), move |stream| async move {
        let mut stream = stream?;
        let item = AssertUnwindSafe(stream.next()).catch_unwind().await.unwrap_or_else(|_| Some(Err(panicked())))?;
        let checked = item.and_then(|message| {
            if fits(&message, json, max_send_bytes) {
                Ok(message)
            } else {
                Err(RpcError::new(ErrorCode::ResourceExhausted, "the message exceeds the send limit"))
            }
        });
        // Dropping the handler's stream frees what it holds now, not when the peer has read the error.
        let rest = checked.is_ok().then_some(stream);
        Some((checked, rest))
    }))
}

/// The limit is on the message, after decompression; the body limit adds the 5-byte envelope
/// of a streaming request.
fn request_limits(max_bytes: usize) -> Limits {
    Limits::default().with_max_message_size(max_bytes).with_max_request_body_size(max_bytes.saturating_add(5))
}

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
    default_message_bytes: Option<usize>,
}

impl Default for RpcRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl RpcRouter {
    /// Creates an empty router.
    pub fn new() -> Self {
        Self { inner: Router::new(), default_message_bytes: None }
    }

    /// Registers a unary RPC method at `<service>/<method>`.
    pub fn route_unary<Req, Res, F, Fut>(mut self, service: &str, method: &str, handler: F) -> Self
    where
        Req: RpcMessage,
        Res: RpcMessage,
        F: Fn(CallContext, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = RpcResult<Res>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let wrapper = FnHandler::new(move |ctx: RequestContext, req: Req| {
            let call_ctx = CallContext::from_connect(&ctx);
            let handler = Arc::clone(&handler);
            async move {
                let res = contain_panic(async { handler(call_ctx, req).await }).await.map_err(|e| e.into_connect_error())?;
                Ok(Response::new(res))
            }
        });
        self.inner = self.inner.route(service, method, wrapper);
        self
    }

    /// Registers a server-streaming RPC method at `<service>/<method>`. A message whose size
    /// in the codec of the call exceeds `max_send_bytes` ends the stream with `resource_exhausted`, as on the Go host.
    pub fn route_server_stream<Req, Res, F, Fut>(mut self, service: &str, method: &str, max_send_bytes: usize, handler: F) -> Self
    where
        Req: RpcMessage,
        Res: RpcMessage,
        F: Fn(CallContext, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = RpcResult<BoxEventStream<Res>>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let wrapper = FnStreamingHandler::new(move |ctx: RequestContext, req: Req| {
            let call_ctx = CallContext::from_connect(&ctx);
            let json = ctx.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(is_json);
            let handler = Arc::clone(&handler);
            async move {
                let stream = contain_panic(async { handler(call_ctx, req).await }).await.map_err(|e| e.into_connect_error())?;
                let mapped = bounded_stream(stream, json, max_send_bytes).map(|item| item.map_err(|e| e.into_connect_error()));
                Ok(Response::new(Box::pin(mapped) as ServiceStream<Res>))
            }
        });
        self.inner = self.inner.route_server_stream(service, method, wrapper);
        self
    }

    /// Every registered method, as `<service>/<method>`.
    pub fn procedures(&self) -> impl Iterator<Item = &str> {
        self.inner.methods()
    }

    /// Raises (or lowers) the request size limit of one registered method. Every other method
    /// keeps the default: [`Self::with_default_message_limit`], else 4 MiB.
    pub fn with_message_limit(mut self, service: &str, method: &str, max_bytes: usize) -> RpcResult<Self> {
        let procedure = format!("{service}/{method}");
        if !self.inner.has_method(&procedure) {
            return Err(RpcError::new(ErrorCode::Internal, "a message limit was set for an unregistered method"));
        }
        self.inner = self.inner.with_route_limits(&procedure, request_limits(max_bytes));
        Ok(self)
    }

    /// Lowers (or raises) the request size limit of every method without one of its own.
    pub fn with_default_message_limit(mut self, max_bytes: usize) -> Self {
        self.default_message_bytes = Some(max_bytes);
        self
    }

    /// The `connectrpc` service serving this router inside `fugue-rpc`.
    pub(crate) fn into_service(self) -> ConnectRpcService {
        let service = ConnectRpcService::new(self.inner);
        match self.default_message_bytes {
            Some(max_bytes) => service.with_limits(request_limits(max_bytes)),
            None => service,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buffa_types::google::protobuf::StringValue;

    fn message(len: usize) -> RpcResult<StringValue> {
        Ok(StringValue { value: "a".repeat(len), ..Default::default() })
    }

    #[tokio::test]
    async fn contains_a_handler_panic_as_internal() {
        let err = contain_panic::<()>(async { panic!("handler bug") }).await.unwrap_err();
        assert_eq!(err.code(), ErrorCode::Internal);
    }

    #[tokio::test]
    async fn ends_a_stream_after_an_oversize_message_or_a_panic() {
        // A StringValue of 8 bytes encodes to 10: tag, length, payload.
        let items: BoxEventStream<StringValue> = Box::pin(futures::stream::iter([message(8), message(9), message(1)]));
        let got: Vec<_> = bounded_stream(items, false, 10).collect().await;
        assert_eq!(got.len(), 2);
        assert!(got[0].is_ok());
        assert_eq!(got[1].as_ref().unwrap_err().code(), ErrorCode::ResourceExhausted);

        let items: BoxEventStream<StringValue> = Box::pin(futures::stream::poll_fn(|_| panic!("stream bug")));
        let got: Vec<_> = bounded_stream(items, false, 10).take(3).collect().await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].as_ref().unwrap_err().code(), ErrorCode::Internal);
    }

    #[tokio::test]
    async fn measures_a_message_in_the_codec_of_the_call() {
        use buffa_types::google::protobuf::BytesValue;
        // 300 bytes encode to 303 in protobuf and 402 in JSON (base64 in quotes).
        for (json, ok) in [(false, true), (true, false)] {
            let value = BytesValue { value: vec![255; 300], ..Default::default() };
            let items: BoxEventStream<BytesValue> = Box::pin(futures::stream::iter([Ok(value)]));
            let got: Vec<_> = bounded_stream(items, json, 400).collect().await;
            assert_eq!(got[0].is_ok(), ok, "json: {json}");
        }
    }

    #[tokio::test]
    async fn drops_the_handler_stream_with_its_terminal_error() {
        let held = Arc::new(());
        let owned = Arc::clone(&held);
        let items = futures::stream::repeat_with(move || {
            let _ = &owned;
            message(20)
        });
        let mut bounded = bounded_stream(Box::pin(items), false, 10);
        assert!(bounded.next().await.unwrap().is_err());
        assert_eq!(Arc::strong_count(&held), 1, "the handler stream outlived its error");
        assert!(bounded.next().await.is_none());
    }

    #[test]
    fn the_codec_is_read_from_the_media_type_alone() {
        for json in ["application/json", "application/connect+json", "Application/GRPC+JSON; charset=utf-8"] {
            assert!(is_json(json), "{json}");
        }
        for other in ["application/proto", "application/connect+proto; schema=json", "application/grpc; x=\"json\""] {
            assert!(!is_json(other), "{other}");
        }
    }
}
