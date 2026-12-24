//! How the bridge fails: closed, bounded and without saying more than it may.
use std::io::Write;
use std::sync::atomic::Ordering;

use crate::harness::{command, until, Bridge, Host, TOKEN};
use fugue_mcp_bridge::MAX_LINE_BYTES;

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
