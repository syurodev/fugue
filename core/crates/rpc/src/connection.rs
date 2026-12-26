//! One accepted Unix connection, driven over hyper with every per-connection bound set here.
//!
//! `connectrpc::Server::serve_connection` lets a peer that opens streams and reads nothing hold
//! several encoded messages per stream, several times what it costs the Go host, and cannot close a
//! connection that is not in use. Fugue drives hyper itself and hands it the `connectrpc` service.
//! It also picks the protocol itself: hyper-util's detection rejects an HTTP/2 preface that arrives
//! split.

use std::future::Future;
use std::io::Cursor;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use connectrpc::ConnectRpcService;
use futures::future::BoxFuture;
use hyper::server::conn::{http1, http2};
use hyper::service::{service_fn, Service};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulConnection;
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::budget::{Budget, Budgeted, Charge};
use crate::hooks::ConnectionHooks;
use crate::paced::{InFlight, Paced};
use crate::peer::ConnMeta;
use crate::watched::Watched;

/// HTTP/2 streams per connection, the Go host's effective value: a client past it opens a second,
/// un-helloed connection.
pub const MAX_STREAMS_PER_CONNECTION: u32 = 250;

/// Largest accepted request head; Host API clients send a few hundred bytes.
pub const MAX_HEADER_LIST_BYTES: u32 = 16 * 1024;

/// Once this much response data of a stream waits to be written, no further message is taken from
/// its handler, so a peer that reads nothing costs one encoded message per stream.
pub const STREAM_SEND_BUFFER_BYTES: usize = 16 * 1024;

/// A connection that by then has sent no request or holds no lease is closed.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// Request data a peer may have on the way to one stream, and to one connection, before the host
/// reads it. hyper's defaults are 1 MiB each, 256 MiB over all connections.
const STREAM_WINDOW_BYTES: u32 = 64 * 1024;
const CONNECTION_WINDOW_BYTES: u32 = 256 * 1024;

/// How long a connection told to go away is kept once it has no request in flight.
const IDLE_GRACE: Duration = Duration::from_secs(1);
/// How long after finding a drained connection idle it is looked at again.
const IDLE_RECHECK: Duration = Duration::from_millis(50);

const HTTP2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// Reads until the bytes are the whole HTTP/2 preface (`true`) or differ from it (`false`, HTTP/1.1),
/// and returns what it consumed. `None` when the peer leaves first.
async fn read_preface(stream: &mut (impl AsyncRead + Unpin)) -> Option<(Vec<u8>, bool)> {
    let mut head = [0u8; HTTP2_PREFACE.len()];
    let mut len = 0;
    while len < head.len() {
        let read = stream.read(&mut head[len..]).await.ok().filter(|read| *read > 0)?;
        len += read;
        if head[..len] != HTTP2_PREFACE[..len] {
            return Some((head[..len].to_vec(), false));
        }
    }
    Some((head.to_vec(), true))
}

/// Runs HTTP/2 stream tasks. hyper detaches them from their connection, so each holds a sender
/// clone: the drain is over only when the receiver sees every clone gone.
#[derive(Clone)]
pub(crate) struct StreamTasks(pub(crate) mpsc::Sender<()>);

impl<F> hyper::rt::Executor<F> for StreamTasks
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    fn execute(&self, task: F) {
        let alive = self.0.clone();
        tokio::spawn(async move {
            task.await;
            drop(alive);
        });
    }
}

/// What one connection needs from the server.
pub(crate) struct Connection {
    pub(crate) service: ConnectRpcService,
    pub(crate) meta: ConnMeta,
    pub(crate) shutdown: watch::Receiver<bool>,
    pub(crate) handshake_timeout: Duration,
    pub(crate) hooks: Arc<dyn ConnectionHooks>,
    pub(crate) streams: StreamTasks,
    /// Shared by every connection of the server.
    pub(crate) budget: Arc<Budget>,
}

/// What the requests seen on a connection tell [`drive`].
#[derive(Default)]
struct Requests {
    any: AtomicBool,
    in_flight: Arc<AtomicUsize>,
    /// The socket is full: responses already handed over are not all written.
    write_blocked: Arc<AtomicBool>,
}

/// Serves `stream` until the peer leaves, `shutdown` turns true, the handshake timeout finds it
/// unused, or the owner ends it; all but the first send GOAWAY first.
pub(crate) async fn serve(connection: Connection, mut stream: UnixStream) {
    let Connection { service, meta, mut shutdown, handshake_timeout, hooks, streams, budget } = connection;
    let deadline = Instant::now() + handshake_timeout;
    let ended = hooks.ended(meta.id);
    let preface = tokio::select! {
        preface = tokio::time::timeout_at(deadline, read_preface(&mut stream)) => preface.ok().flatten(),
        _ = shutdown.wait_for(|stop| *stop) => None,
    };
    let Some((head, is_http2)) = preface else { return };
    // The bytes already read go back in front of the socket.
    let (read, write) = stream.into_split();
    let requests = Arc::new(Requests::default());
    let write = Watched::new(write, Arc::clone(&requests.write_blocked));
    let io = TokioIo::new(tokio::io::join(Cursor::new(head).chain(read), write));

    let seen = Arc::clone(&requests);
    let service = TowerToHyperService::new(service);
    let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
        seen.any.store(true, Ordering::Relaxed);
        let charge = Charge::new(&budget, request.uri(), request.headers());
        let in_flight = InFlight::new(&seen.in_flight, Arc::clone(&charge));
        let mut request = request.map(|body| Budgeted::new(body, charge));
        request.extensions_mut().insert(meta);
        let response = service.call(request);
        async move { response.await.map(|response| response.map(|body| Paced::new(body, in_flight))) }
    });
    let leased = || hooks.is_leased(meta.id);
    if is_http2 {
        let mut builder = http2::Builder::new(streams);
        builder
            .max_concurrent_streams(MAX_STREAMS_PER_CONNECTION)
            .max_header_list_size(MAX_HEADER_LIST_BYTES)
            .initial_stream_window_size(STREAM_WINDOW_BYTES)
            .initial_connection_window_size(CONNECTION_WINDOW_BYTES);
        drive(builder.serve_connection(io, service), deadline, &requests, leased, ended, shutdown).await;
    } else {
        let mut builder = http1::Builder::new();
        // No per-head timeout: it would also cut an idle keep-alive connection that holds a
        // lease. `drive` bounds the first head.
        builder.timer(TokioTimer::new()).header_read_timeout(None).max_buf_size(MAX_HEADER_LIST_BYTES as usize);
        drive(builder.serve_connection(io, service), deadline, &requests, leased, ended, shutdown).await;
    }
}

async fn drive(
    connection: impl GracefulConnection,
    deadline: Instant,
    requests: &Requests,
    leased: impl Fn() -> bool,
    mut ended: BoxFuture<'static, ()>,
    mut shutdown: watch::Receiver<bool>,
) {
    let handshake = tokio::time::sleep_until(deadline);
    tokio::pin!(connection, handshake);
    let mut awaiting_handshake = true;
    let abandoned = loop {
        tokio::select! {
            // A connection error is the peer's: nothing to report and nothing to recover.
            _ = connection.as_mut() => return,
            () = &mut handshake, if awaiting_handshake => {
                if !requests.any.load(Ordering::Relaxed) {
                    return;
                }
                if !leased() {
                    break true;
                }
                awaiting_handshake = false;
            }
            () = &mut ended => break true,
            // A dropped sender means the accept loop is gone: drain as well.
            _ = shutdown.wait_for(|stop| *stop) => break false,
        }
    };
    connection.as_mut().graceful_shutdown();
    linger(connection, abandoned, requests).await;
}

/// Waits for a connection told to go away. A peer that ignores GOAWAY keeps it open: drop it once
/// it has nothing in flight and nothing left to write, and an abandoned one (unused, or ended by
/// its owner) after the grace whatever it has: an answer being written has that long.
///
/// An answer with no body leaves the in-flight count before the connection has been polled to
/// write it, so idle has to hold twice, and the connection is polled before the timer is looked at.
async fn linger(mut connection: Pin<&mut impl Future>, abandoned: bool, requests: &Requests) {
    let mut idle_before = false;
    loop {
        tokio::select! {
            biased;
            _ = connection.as_mut() => return,
            () = tokio::time::sleep(if idle_before { IDLE_RECHECK } else { IDLE_GRACE }) => {}
        }
        let idle = requests.in_flight.load(Ordering::Acquire) == 0 && !requests.write_blocked.load(Ordering::Acquire);
        if abandoned || (idle && idle_before) {
            return;
        }
        idle_before = idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    async fn sniff(chunks: &[&[u8]]) -> Option<(Vec<u8>, bool)> {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let reading = tokio::spawn(async move { read_preface(&mut server).await });
        for chunk in chunks {
            let _ = client.write_all(chunk).await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        drop(client);
        reading.await.unwrap()
    }

    #[tokio::test]
    async fn detects_a_split_preface_and_plain_http() {
        for cut in [1, 16, 23] {
            let got = sniff(&[&HTTP2_PREFACE[..cut], &HTTP2_PREFACE[cut..]]).await;
            assert_eq!(got, Some((HTTP2_PREFACE.to_vec(), true)), "cut at {cut}");
        }
        assert_eq!(sniff(&[b"POST /x"]).await, Some((b"POST /x".to_vec(), false)));
        assert_eq!(sniff(&[&HTTP2_PREFACE[..16]]).await, None);
    }

    /// The handler finishes as the grace expires, and the connection needs one more poll to write
    /// the answer.
    #[tokio::test(start_paused = true)]
    async fn an_answer_finished_at_the_grace_is_still_written() {
        let requests = Requests::default();
        requests.in_flight.store(1, Ordering::Release);
        let written = AtomicBool::new(false);
        let connection = async {
            tokio::time::sleep(IDLE_GRACE).await;
            requests.in_flight.store(0, Ordering::Release);
            tokio::task::yield_now().await;
            written.store(true, Ordering::Release);
            std::future::pending::<()>().await;
        };
        tokio::pin!(connection);
        linger(connection, false, &requests).await;
        assert!(written.load(Ordering::Acquire), "the connection was dropped before it wrote the answer");
    }
}
