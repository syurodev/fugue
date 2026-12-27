//! How the bridge fails: closed, bounded and without saying more than it may.

#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use crate::harness::{command, until, Bridge, Host, HELD, NEVER, TOKEN, WAIT};
use fugue_mcp_bridge::{MAX_LINE_BYTES, MAX_UNANSWERED};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refuses_to_run_without_attaching() {
    let host = Host::start(None);
    let socket = host.socket.to_str().unwrap().to_owned();
    let absent = host.dir.join("absent.sock").to_str().unwrap().to_owned();
    let serve = |socket: &str| ["mcp-bridge".to_owned(), "--socket".to_owned(), socket.to_owned()].to_vec();
    let cases = [
        ("no token", serve(&socket), None, 1),
        ("empty token", serve(&socket), Some(""), 1),
        ("unexpanded placeholder", serve(&socket), Some("${FUGUE_SESSION_TOKEN}"), 1),
        ("wrong token", serve(&socket), Some("another-token"), 1),
        ("no host there", serve(&absent), Some(TOKEN), 1),
        ("no socket", serve(""), Some(TOKEN), 2),
        ("unknown flag", vec!["mcp-bridge".to_owned(), "--token".to_owned(), "x".to_owned()], Some(TOKEN), 2),
    ];
    for (name, args, token, code) in cases {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = command(&args, token).spawn().unwrap();
        // The bridge may have exited before the request is written.
        let _ = child.stdin.take().unwrap().write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n");
        let out = child.wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(code), "{name}: {log}");
        assert!(out.stdout.is_empty(), "{name} wrote to the vendor");
        assert!(!log.contains(TOKEN) && !log.contains("another-token") && !log.contains(&socket), "{name}: {log}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_over_the_cap_ends_the_bridge() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    bridge.call(2, "held");
    until("the call reaches the host", || host.stub.held_started.load(Ordering::SeqCst) == 1).await;
    // The bridge may stop reading before the whole line is written.
    let _ = bridge.send_bytes(&vec![b'a'; MAX_LINE_BYTES + 1]);
    let (code, log) = bridge.finish(false);
    assert_eq!(code, Some(1), "{log}");
    assert!(log.contains("resource_exhausted"), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_host_is_a_readable_tool_error_with_no_local_detail() {
    let mut host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    host.stop().await;
    for id in [2, 3] {
        bridge.call(id, "echo");
        let reply = bridge.reply();
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        assert_eq!(reply["result"]["content"][0]["text"], "the fugue host could not be reached");
    }
    assert_eq!(bridge.finish(true).0, Some(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn calls_past_the_limit_are_refused() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    for id in 0..64 {
        bridge.call(100 + id, "held");
    }
    until("64 calls reach the host", || host.stub.held_started.load(Ordering::SeqCst) == 64).await;
    bridge.call(2, "echo");
    let reply = bridge.reply();
    assert_eq!(reply["id"], 2);
    assert_eq!(reply["result"]["content"][0]["text"], "too many fugue tool calls are already running");
    host.stub.release.add_permits(64);
    for _ in 0..64 {
        assert_eq!(bridge.reply()["result"]["isError"], false);
    }
    assert_eq!(bridge.finish(true).0, Some(0));
}

/// Calls waiting for the user do not take the places of `tools/list`, and an answer too large to pass on
/// says that the tool ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_call_slots_leave_listing_and_a_large_answer_is_told_apart() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    bridge.call(2, "huge");
    let reply = bridge.reply();
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(reply["result"]["content"][0]["text"], "the tool ran, but its answer is too large to pass on");
    for id in 0..64 {
        bridge.call(100 + id, "held");
    }
    until("64 calls reach the host", || host.stub.held_started.load(Ordering::SeqCst) == 64).await;
    bridge.send(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#);
    let list = bridge.reply();
    assert_eq!(list["result"]["tools"][0]["name"], "with_schema", "{list}");
    assert_eq!(bridge.finish(true).0, Some(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_socket_that_is_not_private_is_refused_by_name() {
    let host = Host::start(None);
    std::fs::set_permissions(&host.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = command(&["mcp-bridge", "--socket", host.socket.to_str().unwrap()], Some(TOKEN)).output().unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{log}");
    assert!(log.contains("permission_denied"), "{log}");
}

/// A vendor that stops reading stdout stops being read, so the bridge holds a bounded number of answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vendor_that_stops_reading_is_no_longer_read() {
    const PINGS: usize = 20 * 1000;
    const { assert!(MAX_UNANSWERED < PINGS) };
    let host = Host::start(None);
    let socket = host.socket.to_str().unwrap();
    let mut child = command(&["mcp-bridge", "--socket", socket], Some(TOKEN)).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let (done, written) = channel();
    let writer = std::thread::spawn(move || {
        let init = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
        writeln!(stdin, "{init}").unwrap();
        for id in 1..=PINGS {
            writeln!(stdin, r#"{{"jsonrpc":"2.0","id":{id},"method":"ping"}}"#).unwrap();
        }
        done.send(()).unwrap();
        stdin
    });
    assert!(written.recv_timeout(Duration::from_secs(3)).is_err(), "the bridge read every request while nothing took the answers");
    let replies = BufReader::new(child.stdout.take().unwrap()).lines().take(PINGS + 1).count();
    assert_eq!(replies, PINGS + 1);
    drop(writer.join().unwrap());
    assert!(child.wait().unwrap().success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_output_ends_the_bridge() {
    let host = Host::start(None);
    let socket = host.socket.to_str().unwrap();
    let mut child = command(&["mcp-bridge", "--socket", socket], Some(TOKEN)).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    drop(child.stdout.take());
    // More than one: a child another test is just starting may hold the output's read end for a moment,
    // and an answer written then is not refused.
    let writer = std::thread::spawn(move || {
        while writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).is_ok() {
            std::thread::park_timeout(Duration::from_millis(50));
        }
    });
    let status = exit_of(&mut child, "the bridge kept running with its output closed");
    writer.join().unwrap();
    assert_eq!(status.code(), Some(1));
}

fn exit_of(child: &mut Child, otherwise: &str) -> ExitStatus {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("{otherwise}");
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

/// What a Unix socket takes unread on Linux. macOS takes 8 KiB, so the write below would never
/// return: what is left unread has to be in the socket when the input closes.
#[cfg(target_os = "macos")]
fn hold_as_linux_does(socket: &UnixStream) {
    rustix::net::sockopt::set_socket_send_buffer_size(socket, 212_992).unwrap();
}

#[cfg(not(target_os = "macos"))]
fn hold_as_linux_does(_: &UnixStream) {}

/// The input's end is seen also while no line may be read: stdout is open and nothing takes the answers.
/// Vendors give the bridge a pipe or a socket.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_input_ends_a_bridge_whose_answers_are_not_read() {
    let host = Host::start(None);
    let socket = host.socket.to_str().unwrap();
    for (round, over_a_socket) in [false, true].into_iter().enumerate() {
        let mut bridge = command(&["mcp-bridge", "--socket", socket], Some(TOKEN));
        let ours = over_a_socket.then(|| {
            let (ours, theirs) = UnixStream::pair().unwrap();
            hold_as_linux_does(&ours);
            bridge.stdin(Stdio::from(OwnedFd::from(theirs)));
            ours
        });
        let mut child = bridge.spawn().unwrap();
        // The command holds its copy of the socket until dropped.
        drop(bridge);
        let mut input: Box<dyn Write + Send> = match ours {
            Some(stream) => Box::new(stream),
            None => Box::new(child.stdin.take().unwrap()),
        };
        let init = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
        writeln!(input, "{init}").unwrap();
        writeln!(input, r#"{{"jsonrpc":"2.0","id":"held","method":"tools/call","params":{{"name":"held"}}}}"#).unwrap();
        until("the call reaches the host", || host.stub.held_started.load(Ordering::SeqCst) == round + 1).await;
        // More answers than the output pipe and the places hold; what is left unread fits the input.
        // In one write: a socket charges every small write far more than its bytes.
        let pings: String = (1..=3000).map(|id| format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n")).collect();
        input.write_all(pings.as_bytes()).unwrap();
        drop(input);
        let status = exit_of(&mut child, "the bridge kept running with its input closed");
        assert!(status.success(), "{status}");
        let mut log = String::new();
        child.stderr.take().unwrap().read_to_string(&mut log).unwrap();
        assert!(log.contains("answers the vendor did not take"), "{log}");
        until("the host sees the cancel", || host.stub.held_dropped.load(Ordering::SeqCst) == round + 1).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_request_gives_its_place_back() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    for n in 1..=MAX_UNANSWERED + 8 {
        bridge.call(100 + n as u64, "held");
        until("the call reaches the host", || host.stub.held_started.load(Ordering::SeqCst) == n).await;
        bridge.send(&format!(r#"{{"jsonrpc":"2.0","method":"notifications/cancelled","params":{{"requestId":{}}}}}"#, 100 + n));
        until("the host sees the cancel", || host.stub.held_dropped.load(Ordering::SeqCst) == n).await;
    }
    bridge.call(2, "echo");
    assert_eq!(bridge.reply()["id"], 2);
    assert_eq!(bridge.finish(true).0, Some(0));
}

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;

fn ping(id: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"method\":\"ping\"}}\n")
}

/// Writes `requests` and closes the input, reads stdout `chunk` bytes at a time with `pause` between, and
/// returns how many answers came and what was logged.
fn answers_after_closing_early(socket: &str, over_a_socket: bool, requests: String, chunk: usize, pause: Duration) -> (usize, String) {
    let mut bridge = command(&["mcp-bridge", "--socket", socket], Some(TOKEN));
    let ours = over_a_socket.then(|| {
        let (ours, theirs) = UnixStream::pair().unwrap();
        bridge.stdin(Stdio::from(OwnedFd::from(theirs)));
        ours
    });
    let mut child = bridge.spawn().unwrap();
    drop(bridge);
    let mut input: Box<dyn Write + Send> = match ours {
        Some(stream) => Box::new(stream),
        None => Box::new(child.stdin.take().unwrap()),
    };
    // On its own thread: the bridge takes the requests only as the answers are read.
    let writer = std::thread::spawn(move || input.write_all(format!("{INITIALIZE}\n{requests}").as_bytes()));
    let mut output = child.stdout.take().unwrap();
    let (mut buffer, mut answers) = (vec![0; chunk], 0);
    loop {
        let read = output.read(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        answers += buffer[..read].iter().filter(|b| **b == b'\n').count();
        std::thread::park_timeout(pause);
    }
    writer.join().unwrap().unwrap();
    assert!(exit_of(&mut child, "the bridge did not exit").success());
    let mut log = String::new();
    child.stderr.take().unwrap().read_to_string(&mut log).unwrap();
    (answers, log)
}

/// A vendor may close the input and go on reading: every request it wrote is answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vendor_that_closes_early_and_reads_gets_every_answer() {
    let host = Host::start(Some("overview"));
    let socket = host.socket.to_str().unwrap();
    let pings: String = (1..=1000).map(|id| ping(&id.to_string())).collect();
    for over_a_socket in [false, true] {
        let (answers, log) = answers_after_closing_early(socket, over_a_socket, pings.clone(), 64 << 10, Duration::ZERO);
        assert_eq!((answers, log.as_str()), (1001, ""), "over a socket: {over_a_socket}");
    }
}

/// Also a slow one, whose long answers each take more than a second: with places all taken, and with the
/// answers only waiting to be written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_vendor_that_closes_early_gets_every_answer() {
    let host = Host::start(Some("overview"));
    let socket = host.socket.to_str().unwrap();
    for small in [600, 50] {
        let long = "x".repeat(100 << 10);
        let requests: String = (0..4).map(|_| ping(&long)).chain((1..=small).map(|id| ping(&id.to_string()))).collect();
        let (answers, log) = answers_after_closing_early(socket, false, requests, 8 << 10, Duration::from_millis(100));
        assert_eq!((answers, log.as_str()), (1 + 4 + small, ""), "{small} short requests");
    }
}

/// The server takes nothing while it asks the host for the instructions of `initialize`: closing the input
/// cancels that wait, so nothing times out, and what was written is still answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_input_during_initialize_does_not_wait_for_the_host() {
    let host = Host::start(Some(NEVER));
    let socket = host.socket.to_str().unwrap();
    let pings: String = (1..=1000).map(|id| ping(&id.to_string())).collect();
    let (answers, log) = answers_after_closing_early(socket, false, pings, 64 << 10, Duration::ZERO);
    assert_eq!((answers, log.as_str()), (1001, ""));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instructions_skipped_for_busy_queries_are_logged() {
    let host = Host::start(Some(HELD));
    let mut bridge = Bridge::start(&host);
    host.stub.release.add_permits(1);
    bridge.initialize("2025-06-18");
    for id in 2..=10 {
        bridge.send(&INITIALIZE.replace("\"id\":0", &format!("\"id\":{id}")));
    }
    // Eight wait for the host; the ninth is answered without it.
    assert!(bridge.reply()["result"].get("instructions").is_none());
    host.stub.release.add_permits(8);
    for _ in 0..8 {
        assert_eq!(bridge.reply()["result"]["instructions"], HELD);
    }
    let (code, log) = bridge.finish(true);
    assert_eq!(code, Some(0));
    assert!(log.contains("skipped the instructions"), "{log}");
}
