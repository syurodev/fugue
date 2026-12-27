//! Test-only server behind the transport checks in `cmd/fugue` (FUG-570). It serves synthetic
//! `fugue.probe.v1.Probe` methods over the real `BoundUnixServer`, so limits, streaming, drain and
//! leaks are measured on the code `fugue-hostd` runs. It is never part of a release build.
//!
//! `FUGUE_PROBE_SOCKET` names the socket, inside a `0700` directory. Stdin is a pipe the harness
//! holds: its end ends the probe.

use std::io::Write;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use buffa_types::google::protobuf::{BytesValue, Empty, StringValue, UInt32Value};
use fugue_rpc::{
    BoundUnixServer, BoxEventStream, ConnectionHooks, ConnectionId, ErrorCode, RpcError, RpcResult, RpcRouter, ShutdownHandle,
    UnixServerBuilder,
};
use futures::stream;
use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
use tokio::sync::{oneshot, watch};

const SERVICE: &str = "fugue.probe.v1.Probe";
/// The largest message any Go host service accepts (`app.MemoryExportImportWireMaxBytes`).
const LARGE_MESSAGE_BYTES: usize = 32 * 1024 * 1024 + 64 * 1024;
/// The Go host's `Subscribe` frame cap; `rate` = `OVERSIZE_RATE` produces one message past it.
const STREAM_SEND_MAX_BYTES: usize = 4 << 20;
const OVERSIZE_RATE: u32 = u32::MAX;
const PACED_PAYLOAD_BYTES: usize = 256;
const FLOOD_PAYLOAD_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct Counters {
    streams: AtomicU64,
    produced: AtomicU64,
    sleeping: AtomicU64,
}

/// Counts a stream while its state is alive, so a leaked stream is visible in `Stats`.
struct Live(Arc<Counters>);

impl Drop for Live {
    fn drop(&mut self) {
        self.0.streams.fetch_sub(1, Ordering::SeqCst);
    }
}

fn stats(counters: &Counters) -> String {
    let tasks = tokio::runtime::Handle::current().metrics().num_alive_tasks();
    let streams = counters.streams.load(Ordering::SeqCst);
    let produced = counters.produced.load(Ordering::SeqCst);
    let sleeping = counters.sleeping.load(Ordering::SeqCst);
    format!("{{\"tasks\":{tasks},\"streams\":{streams},\"produced\":{produced},\"sleeping\":{sleeping}}}")
}

/// `rate` messages per second, or as fast as the peer reads when zero; ends on shutdown.
fn produce(counters: Arc<Counters>, rate: u32, end: watch::Receiver<bool>) -> BoxEventStream<BytesValue> {
    counters.streams.fetch_add(1, Ordering::SeqCst);
    let live = Live(Arc::clone(&counters));
    let (size, period) = match rate {
        0 => (FLOOD_PAYLOAD_BYTES, None),
        OVERSIZE_RATE => (STREAM_SEND_MAX_BYTES, None),
        r => (PACED_PAYLOAD_BYTES, Some(tokio::time::interval(Duration::from_secs(1) / r))),
    };
    Box::pin(stream::unfold((live, period, end), move |(live, mut period, mut end)| async move {
        if *end.borrow() {
            return None;
        }
        if let Some(interval) = period.as_mut() {
            tokio::select! {
                _ = interval.tick() => {}
                _ = end.changed() => return None,
            }
        }
        live.0.produced.fetch_add(1, Ordering::Relaxed);
        let message = BytesValue { value: vec![b'x'; size], ..Default::default() };
        Some((Ok(message), (live, period, end)))
    }))
}

fn router(counters: Arc<Counters>, shutdown: ShutdownHandle, end_tx: Arc<watch::Sender<bool>>) -> RpcResult<RpcRouter> {
    let stats_counters = Arc::clone(&counters);
    let stream_end = Arc::clone(&end_tx);
    let sleepers = Arc::clone(&counters);
    RpcRouter::new()
        .route_unary(SERVICE, "Echo", |_, req: BytesValue| async move { Ok(req) })
        .route_unary(SERVICE, "EchoLarge", |_, req: BytesValue| async move { Ok(req) })
        .route_unary(SERVICE, "Sleep", move |_, req: UInt32Value| {
            let sleepers = Arc::clone(&sleepers);
            async move {
                sleepers.sleeping.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(u64::from(req.value))).await;
                sleepers.sleeping.fetch_sub(1, Ordering::SeqCst);
                Ok(req)
            }
        })
        .route_unary(SERVICE, "Fail", |_, _: Empty| async move {
            Err::<Empty, _>(RpcError::new(ErrorCode::FailedPrecondition, "probe failure"))
        })
        .route_unary(SERVICE, "Stats", move |_, _: Empty| {
            let value = stats(&stats_counters);
            async move { Ok(StringValue { value, ..Default::default() }) }
        })
        .route_unary(SERVICE, "Shutdown", move |_, _: Empty| {
            let _ = end_tx.send(true);
            shutdown.trigger(false);
            async move { Ok(Empty::default()) }
        })
        .route_server_stream(SERVICE, "Stream", STREAM_SEND_MAX_BYTES, move |_, req: UInt32Value| {
            let stream = produce(Arc::clone(&counters), req.value, stream_end.subscribe());
            async move { Ok(stream) }
        })
        .with_message_limit(SERVICE, "EchoLarge", LARGE_MESSAGE_BYTES)
}

/// The probe has no `Hello`: every connection that sends a request counts as leased.
struct KeepAll;

impl ConnectionHooks for KeepAll {
    fn is_leased(&self, _: ConnectionId) -> bool {
        true
    }
}

/// The line protocol with the Go harness.
fn report(line: &str) -> RpcResult<()> {
    writeln!(std::io::stdout(), "{line}").map_err(|_| RpcError::new(ErrorCode::Internal, "failed to write to stdout"))
}

fn fail(message: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "rpc_probe: {message}");
    ExitCode::FAILURE
}

async fn run(socket: String) -> RpcResult<()> {
    let config = UnixServerBuilder::new().socket_path(socket).build()?;
    let bound = BoundUnixServer::bind(config)?;
    let (shutdown, shutdown_rx) = ShutdownHandle::new();
    let (end_tx, _) = watch::channel(false);
    let counters = Arc::new(Counters::default());
    let router = router(Arc::clone(&counters), shutdown, Arc::new(end_tx))?;
    report("ready")?;
    bound.serve(router, shutdown_rx, Arc::new(KeepAll)).await?;
    report(&format!("exit {}", stats(&counters)))?;
    Ok(())
}

/// The checks hold more connections than the 256 files macOS gives a process. `fugue-hostd` raises
/// its limit as it starts, so the probe does too; a limit that stays shows in the checks.
fn raise_open_files() {
    let limit = getrlimit(Resource::Nofile);
    let wanted = limit.maximum.map_or(10_240, |hard| hard.min(10_240));
    if limit.current.is_some_and(|soft| soft < wanted) {
        let _ = setrlimit(Resource::Nofile, Rlimit { current: Some(wanted), ..limit });
    }
}

/// Ends with the test binary: the pipe closes however that process ends, also when it runs no
/// cleanup. A thread of its own, as a read of stdin cannot be cancelled.
fn harness_gone() -> oneshot::Receiver<()> {
    let (gone, ended) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = gone.send(());
    });
    ended
}

fn main() -> ExitCode {
    raise_open_files();
    let Ok(socket) = std::env::var("FUGUE_PROBE_SOCKET") else {
        return fail("FUGUE_PROBE_SOCKET is not set");
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => return fail(&err.to_string()),
    };
    let gone = harness_gone();
    let served = async {
        tokio::select! {
            served = run(socket) => served,
            _ = gone => Ok(()),
        }
    };
    match runtime.block_on(served) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => fail(&err.to_string()),
    }
}
