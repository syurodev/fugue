//! One HTTP/2 prior-knowledge (h2c) connection over the host's unix socket, speaking Connect with binary
//! protobuf: unary calls (`application/proto`) and server streams (`application/connect+proto`).
//! It mirrors `desktop/src/hostlink/{link,unary}.ts` and the Go `pkg/client` transport: one connection,
//! no reconnects of its own, and a drop is reported as unavailable.

use std::path::Path;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::client::conn::http2::{self, SendRequest};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use prost::Message;
use tokio::sync::watch;

use super::allowlist::{self, CallKind};
use super::envelope::{frame, EnvelopeReader, FLAG_COMPRESSED, FLAG_END_STREAM, MAX_MESSAGE_BYTES};
use super::error::LinkError;
use super::methods::{Stream, Unary};
use super::trust::dial_trusted;
use super::wire;

const UNARY_TIMEOUT: Duration = Duration::from_secs(30);
/// What a dead connection costs at most: a trusted local socket answers at once or not at all.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a stream open waits for the response headers. The host sends nothing before a stream's first
/// message, so a topic resumed from a cursor with nothing missed is quiet and its headers are late for as
/// long as the topic is quiet (the Electron hostlink waits without a limit too). A dead connection still
/// ends the wait: the request fails with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeaderWait {
    Timed,
    Untimed,
}

#[derive(Clone)]
pub struct Link {
    send: SendRequest<Full<Bytes>>,
    closed: watch::Receiver<bool>,
}

impl Link {
    /// Trust checks, dial, HTTP/2 handshake. Nothing is sent before the checks pass.
    pub async fn connect(socket: &Path) -> Result<Self, LinkError> {
        let stream = dial_trusted(socket).await?;
        let handshake = http2::handshake(TokioExecutor::new(), TokioIo::new(stream));
        let (send, connection) = tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake)
            .await
            .map_err(|_| LinkError::Unavailable)?
            .map_err(|_| LinkError::Unavailable)?;
        let (closed_tx, closed) = watch::channel(false);
        tokio::spawn(async move {
            // Whether it ends cleanly or not, the lease is gone: callers see it as a lost connection.
            let _ = connection.await;
            let _ = closed_tx.send(true);
        });
        Ok(Self { send, closed })
    }

    /// Resolves when the connection is gone.
    pub async fn closed(&self) {
        let mut closed = self.closed.clone();
        // An error means the sender is gone, which only happens after the connection task ended.
        let _ = closed.wait_for(|gone| *gone).await;
    }

    fn request(&self, path: &str, content_type: &str, body: Bytes) -> Result<Request<Full<Bytes>>, LinkError> {
        Request::builder()
            .method(Method::POST)
            .uri(format!("http://fugue{path}"))
            .header("content-type", content_type)
            .header("connect-protocol-version", "1")
            .header("connect-accept-encoding", "identity")
            .header("accept-encoding", "identity")
            .body(Full::new(body))
            .map_err(|_| LinkError::Protocol("the request could not be built"))
    }

    async fn send(&self, request: Request<Full<Bytes>>) -> Result<Response<Incoming>, LinkError> {
        let mut send = self.send.clone();
        send.ready().await.map_err(|_| LinkError::Unavailable)?;
        send.send_request(request).await.map_err(|_| LinkError::Unavailable)
    }

    pub async fn unary<Req: Message, Res: Message + Default>(&self, method: &Unary<Req, Res>, message: &Req) -> Result<Res, LinkError> {
        let body = message.encode_to_vec();
        // The gate runs before anything is built: an unlisted method or an oversize request never leaves.
        allowlist::check(method.path, CallKind::Unary, body.len())?;
        let request = self.request(method.path, "application/proto", Bytes::from(body))?;
        tokio::time::timeout(UNARY_TIMEOUT, async {
            let response = self.send(request).await?;
            let status = response.status();
            let body =
                Limited::new(response.into_body(), MAX_MESSAGE_BYTES).collect().await.map_err(|_| LinkError::Unavailable)?.to_bytes();
            if status != StatusCode::OK {
                return Err(wire::unary_error(&body));
            }
            Res::decode(body).map_err(|_| LinkError::Protocol("a response did not decode"))
        })
        .await
        .map_err(|_| LinkError::Unavailable)?
    }

    /// Opens a server stream. Dropping the returned stream cancels it on the wire.
    pub async fn server_stream<Req: Message, Res: Message + Default>(
        &self,
        method: &Stream<Req, Res>,
        message: &Req,
        wait: HeaderWait,
    ) -> Result<ServerStream<Res>, LinkError> {
        let body = message.encode_to_vec();
        allowlist::check(method.path, CallKind::ServerStream, body.len())?;
        let payload = frame(0, &body).map_err(|_| LinkError::Protocol("the request is too large"))?;
        let request = self.request(method.path, "application/connect+proto", payload)?;
        // Only the send and the wait for headers are timed: an open stream may be quiet for long.
        let response = match wait {
            HeaderWait::Timed => tokio::time::timeout(UNARY_TIMEOUT, self.send(request)).await.map_err(|_| LinkError::Unavailable)??,
            HeaderWait::Untimed => self.send(request).await?,
        };
        if response.status() != StatusCode::OK {
            let body = tokio::time::timeout(UNARY_TIMEOUT, Limited::new(response.into_body(), MAX_MESSAGE_BYTES).collect())
                .await
                .map_err(|_| LinkError::Unavailable)?
                .map_err(|_| LinkError::Unavailable)?
                .to_bytes();
            return Err(wire::unary_error(&body));
        }
        Ok(ServerStream { body: response.into_body(), reader: EnvelopeReader::default(), ended: false, _kind: std::marker::PhantomData })
    }
}

pub struct ServerStream<Res> {
    body: Incoming,
    reader: EnvelopeReader,
    ended: bool,
    _kind: std::marker::PhantomData<fn() -> Res>,
}

impl<Res: Message + Default> ServerStream<Res> {
    /// The next message, `Ok(None)` after a clean end-stream envelope. A connection that drops, or a body
    /// that ends without the end-stream envelope, is `Unavailable`; the host's own error comes through
    /// as `Refused`.
    pub async fn next(&mut self) -> Result<Option<Res>, LinkError> {
        loop {
            if self.ended {
                return Ok(None);
            }
            if let Some(envelope) = self.reader.next().map_err(|_| LinkError::Protocol("an envelope is too large"))? {
                if envelope.flags & FLAG_COMPRESSED != 0 {
                    return Err(LinkError::Protocol("the host compressed a message that was not requested"));
                }
                if envelope.flags & FLAG_END_STREAM != 0 {
                    self.ended = true;
                    wire::end_stream(&envelope.data)?;
                    return Ok(None);
                }
                return Res::decode(envelope.data).map(Some).map_err(|_| LinkError::Protocol("a stream message did not decode"));
            }
            match self.body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        self.reader.push(&data);
                    }
                }
                Some(Err(_)) | None => return Err(LinkError::Unavailable),
            }
        }
    }
}
