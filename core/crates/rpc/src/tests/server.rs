use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use buffa_types::google::protobuf::{BytesValue, StringValue};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::server_config::UnixServerBuilder;
use crate::stream::BoxEventStream;

const SMALL_BYTES: usize = 100;

/// The bounds on what a peer sends and on what it leaves unread.
mod limits;
/// What one connection, and all of them together, may hold at shutdown and under load.
mod transport;

/// Records what the server reports; `leased` answers `is_leased`.
#[derive(Default)]
struct Hooks {
    leased: bool,
    closed: AtomicUsize,
    refused: Mutex<Vec<(Refusal, u64)>>,
    /// True once the owner ends its connections.
    ends: watch::Sender<bool>,
}

impl ConnectionHooks for Hooks {
    fn is_leased(&self, _: ConnectionId) -> bool {
        self.leased
    }

    fn ended(&self, _: ConnectionId) -> futures::future::BoxFuture<'static, ()> {
        let mut ends = self.ends.subscribe();
        Box::pin(async move {
            let _ = ends.wait_for(|ends| *ends).await;
        })
    }

    fn closed(&self, _: ConnectionId) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }

    fn refused(&self, reason: Refusal, count: u64) {
        self.refused.lock().unwrap().push((reason, count));
    }
}

/// Method `p.S/M` echoes; `p.S/Pending` never answers; `p.S/Short` answers after a moment;
/// `p.S/Block` blocks its thread.
struct Server {
    dir: std::path::PathBuf,
    hooks: Arc<Hooks>,
    shutdown: ShutdownHandle,
    serving: tokio::task::JoinHandle<RpcResult<()>>,
    /// 1 while `Block` runs, 2 once it has returned.
    block: Arc<AtomicU64>,
    /// The `Pending` and `Short` handlers entered so far.
    waiting: Arc<AtomicU64>,
    /// Lets `Block` return.
    unblock: std::sync::mpsc::Sender<()>,
}

impl Server {
    fn start(name: &str, leased: bool, configure: impl FnOnce(UnixServerBuilder) -> UnixServerBuilder) -> Self {
        Self::start_as(name, leased, configure, |_| {})
    }

    fn start_as(
        name: &str,
        leased: bool,
        configure: impl FnOnce(UnixServerBuilder) -> UnixServerBuilder,
        adjust: impl FnOnce(&mut BoundUnixServer),
    ) -> Self {
        let dir = std::env::temp_dir().join(format!("fugue-rpc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        verify_private_dir(&dir, current_euid().unwrap(), true).unwrap();
        let config = configure(UnixServerBuilder::new().socket_path(dir.join("s"))).build().unwrap();
        let mut bound = BoundUnixServer::bind(config).unwrap();
        adjust(&mut bound);
        let block = Arc::new(AtomicU64::new(0));
        let entered = Arc::clone(&block);
        let waiting = Arc::new(AtomicU64::new(0));
        let (pending, short, flood) = (Arc::clone(&waiting), Arc::clone(&waiting), Arc::clone(&waiting));
        let (unblock, released) = std::sync::mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let router =
            RpcRouter::new()
                .route_unary("p.S", "M", |_, r: StringValue| async move { Ok(r) })
                .route_unary("p.S", "Pending", move |_, _: StringValue| {
                    pending.fetch_add(1, Ordering::SeqCst);
                    std::future::pending::<RpcResult<StringValue>>()
                })
                .route_unary("p.S", "Short", move |_, r: StringValue| {
                    short.fetch_add(1, Ordering::SeqCst);
                    async move {
                        // Well within the grace an ended connection has.
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        Ok(r)
                    }
                })
                .route_unary("p.S", "Slow", |_, r: StringValue| async move {
                    // Longer than the grace a drained connection is given.
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                    Ok(r)
                })
                .route_unary("p.S", "Huge", |_, _: StringValue| async move {
                    Ok(StringValue { value: "x".repeat(1 << 20), ..Default::default() })
                })
                .route_unary("p.S", "Small", |_, _: StringValue| async move {
                    Ok(StringValue { value: "x".repeat(SMALL_BYTES), ..Default::default() })
                })
                .route_server_stream("p.S", "Stream", 400, |_, _: StringValue| async move {
                    // 303 bytes in protobuf, 402 in JSON: base64 in quotes.
                    let message = BytesValue { value: vec![255; 300], ..Default::default() };
                    let stream: BoxEventStream<BytesValue> = Box::pin(futures::stream::iter([Ok(message)]));
                    Ok(stream)
                })
                .route_unary("p.S", "Large", |_, r: StringValue| async move { Ok(r) })
                .with_message_limit("p.S", "Large", 8 << 20)
                .unwrap()
                .route_server_stream("p.S", "Flood", 128 << 10, move |_, _: StringValue| {
                    let produced = Arc::clone(&flood);
                    async move { Ok(limits::flood(produced)) }
                })
                .route_unary("p.S", "Block", move |_, r: StringValue| {
                    let entered = Arc::clone(&entered);
                    let released = Arc::clone(&released);
                    async move {
                        entered.store(1, Ordering::SeqCst);
                        // Blocks the thread, as a store write would: it cannot be cancelled. The
                        // worker hands its timers and sockets to another thread first.
                        tokio::task::block_in_place(|| {
                            let _ = released.lock().unwrap().recv_timeout(Duration::from_secs(20));
                        });
                        entered.store(2, Ordering::SeqCst);
                        Ok(r)
                    }
                });
        let hooks = Arc::new(Hooks { leased, ..Hooks::default() });
        let (shutdown, rx) = ShutdownHandle::new();
        let serving = tokio::spawn(bound.serve(router, rx, hooks.clone()));
        Self { dir, hooks, shutdown, serving, block, waiting, unblock }
    }

    async fn dial(&self) -> UnixStream {
        UnixStream::connect(self.dir.join("s")).await.unwrap()
    }

    async fn stop(self) -> RpcResult<()> {
        self.shutdown.trigger(false);
        let result = self.serving.await.unwrap();
        let _ = std::fs::remove_dir_all(&self.dir);
        result
    }
}

/// One HTTP/1.1 call of the echo method; false when the connection is gone.
async fn call_http1(client: &mut UnixStream) -> bool {
    let head = b"POST /p.S/M HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 0\r\n\r\n";
    if client.write_all(head).await.is_err() {
        return false;
    }
    let mut reply = [0u8; 512];
    let read = tokio::time::timeout(Duration::from_secs(5), client.read(&mut reply)).await.unwrap();
    read.is_ok_and(|n| reply[..n].starts_with(b"HTTP/1.1 200"))
}

/// An HTTP/2 preface and one request of `/p.S/<method>` with an empty message.
fn h2_call(method: &str) -> Vec<u8> {
    let mut out = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0".to_vec();
    let path = format!("/p.S/{method}");
    // :method POST and :scheme http are static entries; the rest are literals.
    let mut block = vec![0x83, 0x86, 0x04, path.len() as u8];
    block.extend(path.as_bytes());
    block.extend([0x01, 1, b'f', 0x0f, 0x10, 17]);
    block.extend(b"application/proto");
    out.extend([0, 0, block.len() as u8, 1, 0x5, 0, 0, 0, 1]);
    out.extend(block);
    out
}

/// Whether the server closes `client` within `limit`, reading and discarding what it sends.
async fn closed_within(client: &mut UnixStream, limit: Duration) -> bool {
    let mut sink = Vec::new();
    tokio::time::timeout(limit, client.read_to_end(&mut sink)).await.is_ok()
}

async fn until(what: &str, condition: impl Fn() -> bool) {
    let wait = async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(10), wait).await.is_ok(), "{what}");
}

#[test]
fn shutdown_handle_is_idempotent_and_escalates_to_force() {
    let (handle, rx) = ShutdownHandle::new();
    assert!(!handle.is_triggered());
    handle.trigger(false);
    assert!(handle.is_triggered());
    assert_eq!(*rx.borrow(), Some(false));
    handle.trigger(true);
    assert_eq!(*rx.borrow(), Some(true));
    handle.trigger(false);
    assert_eq!(*rx.borrow(), Some(true));
}

#[tokio::test]
async fn closes_a_peer_with_another_uid_before_reading_anything_and_reports_it() {
    // Only root can dial as another user, so the server expects a different one instead.
    let server = Server::start_as("peer", true, |b| b, |bound| bound.expected_uid = bound.expected_uid.wrapping_add(1));
    let mut client = server.dial().await;
    let _ = client.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n").await;
    let mut reply = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut reply)).await.unwrap();
    assert!(read.is_err() || reply.is_empty(), "a rejected peer got {} bytes", reply.len());
    let hooks = Arc::clone(&server.hooks);
    server.stop().await.unwrap();
    assert_eq!(*hooks.refused.lock().unwrap(), [(Refusal::PeerUid, 1)]);
}

#[tokio::test]
async fn a_connection_that_is_ending_does_not_fill_the_cap() {
    // On this runtime a spawned task has not run before the first await, as a closed connection
    // may not have on a loaded host.
    let mut tasks = JoinSet::new();
    for _ in 0..2 {
        tasks.spawn(async {});
    }
    assert!(make_room(&mut tasks, 2).await, "connections about to end fill the cap");
}

#[tokio::test]
async fn refuses_and_reports_a_connection_past_the_cap() {
    // Both ends of every connection are in this process. A host raises its limit when it starts;
    // macOS gives 256 open files otherwise.
    let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile);
    let wanted = 4 * MAX_CONNECTIONS as u64;
    if limit.current.is_some_and(|current| current < wanted) {
        let raised = rustix::process::Rlimit { current: Some(wanted), ..limit };
        rustix::process::setrlimit(rustix::process::Resource::Nofile, raised).unwrap();
    }
    let server = Server::start("cap", true, |b| b);
    let mut held = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        held.push(server.dial().await);
    }
    let mut extra = server.dial().await;
    assert!(closed_within(&mut extra, Duration::from_secs(5)).await);
    assert_eq!(*server.hooks.refused.lock().unwrap(), [(Refusal::ConnectionCap, 1)]);
    drop(held);
    server.stop().await.unwrap();
}

#[tokio::test]
async fn releases_a_connection_aborted_in_a_request() {
    let server = Server::start("abort", true, |b| b);
    let mut client = server.dial().await;
    client
        .write_all(b"POST /p.S/Pending HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 0\r\n\r\n")
        .await
        .unwrap();
    // An answered call on a second connection shows the accept loop is past the first.
    assert!(call_http1(&mut server.dial().await).await);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let hooks = Arc::clone(&server.hooks);
    server.shutdown.trigger(true);
    server.serving.await.unwrap().unwrap();
    assert_eq!(hooks.closed.load(Ordering::SeqCst), 2, "a connection cut at shutdown kept its lease");
    let _ = std::fs::remove_dir_all(&server.dir);
}

#[tokio::test]
async fn closes_a_silent_and_a_half_preface_connection_at_the_handshake_timeout() {
    let server = Server::start("silent", true, |b| b.handshake_timeout(Duration::from_millis(200)));
    for sent in [&b""[..], &b"PRI * HTTP/2.0\r\n"[..]] {
        let mut client = server.dial().await;
        client.write_all(sent).await.unwrap();
        assert!(closed_within(&mut client, Duration::from_secs(5)).await, "kept after {} bytes", sent.len());
    }
    server.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_its_owner_ends_is_closed_once_its_answer_is_out() {
    let server = Server::start("ended", true, |b| b);
    let mut idle = server.dial().await;
    assert!(call_http1(&mut idle).await);
    let mut busy = server.dial().await;
    let head = b"POST /p.S/Block HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 0\r\n\r\n";
    busy.write_all(head).await.unwrap();
    until("the handler did not run", || server.block.load(Ordering::SeqCst) == 1).await;
    server.hooks.ends.send_replace(true);
    assert!(closed_within(&mut idle, Duration::from_secs(5)).await, "an idle leased connection stayed");
    server.unblock.send(()).unwrap();
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), busy.read_to_end(&mut answer)).await;
    assert!(read.is_ok() && answer.starts_with(b"HTTP/1.1 200"), "the answer under way was cut");
    server.stop().await.unwrap();
}

#[tokio::test]
async fn an_ended_connection_gets_an_answer_still_awaited_and_is_not_held_by_one_that_never_comes() {
    let server = Server::start("ended-await", true, |b| b);
    let request =
        |method: &str| format!("POST /p.S/{method} HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 0\r\n\r\n");
    let mut short = server.dial().await;
    short.write_all(request("Short").as_bytes()).await.unwrap();
    let mut stuck = server.dial().await;
    stuck.write_all(request("Pending").as_bytes()).await.unwrap();
    until("the handlers did not run", || server.waiting.load(Ordering::SeqCst) == 2).await;
    server.hooks.ends.send_replace(true);
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), short.read_to_end(&mut answer)).await;
    assert!(read.is_ok() && answer.starts_with(b"HTTP/1.1 200"), "the answer still awaited was cut");
    assert!(closed_within(&mut stuck, Duration::from_secs(5)).await, "a call that never ends held the connection");
    server.stop().await.unwrap();
}

#[tokio::test]
async fn a_leased_connection_stays_and_an_unleased_one_is_closed_after_the_handshake_timeout() {
    for (name, leased) in [("leased", true), ("unleased", false)] {
        let server = Server::start(name, leased, |b| b.handshake_timeout(Duration::from_millis(200)));
        let mut http1 = server.dial().await;
        assert!(call_http1(&mut http1).await);
        let mut http2 = server.dial().await;
        http2.write_all(&h2_call("M")).await.unwrap();
        // Past the timeout and past the grace given to a peer that ignores GOAWAY.
        let h2_closed = closed_within(&mut http2, Duration::from_millis(2500)).await;
        assert_eq!(h2_closed, !leased, "{name} h2");
        assert_eq!(call_http1(&mut http1).await, leased, "{name} http/1.1 keep-alive");
        server.stop().await.unwrap();
    }
}

#[tokio::test]
async fn drops_an_idle_peer_that_ignores_goaway_well_before_the_drain_timeout() {
    let server = Server::start("goaway", true, |b| b.drain_timeout(Duration::from_secs(20)));
    let mut idle = server.dial().await;
    idle.write_all(&h2_call("M")).await.unwrap();
    let mut first = [0u8; 9];
    idle.read_exact(&mut first).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server.stop()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn serve_returns_only_after_a_detached_stream_handler() {
    let server = Server::start("straggler", true, |b| b.drain_timeout(Duration::from_millis(100)));
    let mut client = server.dial().await;
    client.write_all(&h2_call("Block")).await.unwrap();
    let block = Arc::clone(&server.block);
    until("the handler starts", || block.load(Ordering::SeqCst) == 1).await;
    let unblock = server.unblock.clone();
    let stopping = tokio::spawn(server.stop());
    // Well past the drain timeout.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!stopping.is_finished(), "serve() returned while a handler was still running");
    unblock.send(()).unwrap();
    stopping.await.unwrap().unwrap();
    assert_eq!(block.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handler_past_the_straggler_timeout_is_an_error() {
    let server = Server::start("stuck", true, |b| b.drain_timeout(Duration::from_millis(50)).straggler_timeout(Duration::from_millis(50)));
    let mut client = server.dial().await;
    client.write_all(&h2_call("Block")).await.unwrap();
    let block = Arc::clone(&server.block);
    until("the handler starts", || block.load(Ordering::SeqCst) == 1).await;
    let unblock = server.unblock.clone();
    assert_eq!(server.stop().await.unwrap_err().code(), ErrorCode::Unavailable);
    unblock.send(()).unwrap();
    until("the handler ends", || block.load(Ordering::SeqCst) == 2).await;
}

#[tokio::test]
async fn a_pending_async_handler_does_not_hold_the_drain() {
    let server = Server::start("pending", true, |b| b.drain_timeout(Duration::from_millis(100)));
    let mut client = server.dial().await;
    client.write_all(&h2_call("Pending")).await.unwrap();
    let mut first = [0u8; 9];
    client.read_exact(&mut first).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server.stop()).await.unwrap().unwrap();
}
