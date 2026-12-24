//! The bridge binary as a vendor sees it: the MCP subset, concurrency, cancellation and negotiation.
use std::sync::atomic::Ordering;

use crate::harness::{until, Bridge, Host, NEVER};
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn speaks_the_mcp_subset_while_a_call_waits() {
    let host = Host::start(Some("pinned: repo rules"));
    let mut bridge = Bridge::start(&host);
    let init = bridge.initialize("2099-01-01");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["capabilities"], json!({"tools": {}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "fugue");
    assert_eq!(init["result"]["instructions"], "pinned: repo rules");

    // Noise and notifications get no answer; the next reply is the list's.
    bridge.send("not json at all");
    bridge.send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let list = bridge.reply();
    assert_eq!(list["id"], 2);
    assert_eq!(
        list["result"]["tools"],
        json!([
            {"name": "with_schema", "description": "d", "inputSchema": {"type": "object", "required": ["a"]}},
            {"name": "without_schema", "inputSchema": {"type": "object"}},
            {"name": "list_schema", "inputSchema": {"type": "object"}},
        ])
    );

    bridge.call(10, "held");
    bridge.send(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo","arguments":{"a":1}}}"#);
    let echo = bridge.reply();
    assert_eq!(echo["id"], 3);
    assert_eq!(echo["result"]["content"], json!([{"type": "text", "text": "echo:{\"a\":1}"}]));
    assert_eq!(echo["result"]["isError"], false);
    host.stub.release.add_permits(1);
    assert_eq!(bridge.reply()["id"], 10);

    for (id, name, text) in [(4, "refused", "the tool is not available to this session"), (5, "denied", "denied:{}")] {
        bridge.call(id, name);
        let reply = bridge.reply();
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        assert_eq!(reply["result"]["content"][0]["text"], text);
    }
    for (line, code) in [
        (r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{}}"#, -32602),
        (r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":""}}"#, -32602),
        (r#"{"jsonrpc":"2.0","id":8,"method":"prompts/list"}"#, -32601),
        (r#"{"jsonrpc":"2.0","id":9,"method":"made/up"}"#, -32601),
    ] {
        bridge.send(line);
        let reply = bridge.reply();
        assert_eq!(reply["error"]["code"], code, "{reply}");
    }
    bridge.send(r#"{"jsonrpc":"2.0","id":11,"method":"ping"}"#);
    assert_eq!(bridge.reply()["result"], json!({}));
    assert_eq!(bridge.finish(true).0, Some(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_request_cancels_the_call_in_the_host() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    let init = bridge.initialize("2025-06-18");
    assert!(init["result"].get("instructions").is_none(), "{init}");
    bridge.call(2, "held");
    until("the call reaches the host", || host.stub.held_started.load(Ordering::SeqCst) == 1).await;
    bridge.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2,"reason":"user"}}"#);
    until("the host sees the cancel", || host.stub.held_dropped.load(Ordering::SeqCst) == 1).await;
    bridge.send(r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#);
    assert_eq!(bridge.reply()["id"], 3, "a cancelled request gets no answer");
    assert_eq!(bridge.finish(true).0, Some(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_input_cancels_running_calls_and_exits() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    bridge.call(2, "held");
    until("the call reaches the host", || host.stub.held_started.load(Ordering::SeqCst) == 1).await;
    let started = std::time::Instant::now();
    assert_eq!(bridge.finish(true).0, Some(0));
    // `rmcp` alone would drain a running call for five seconds.
    assert!(started.elapsed().as_secs() < 3, "{:?}", started.elapsed());
    until("the host sees the cancel", || host.stub.held_dropped.load(Ordering::SeqCst) == 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn negotiates_the_revision_the_client_asks_for() {
    let host = Host::start(None);
    for (asked, answered) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("2026-07-28", "2025-06-18"),
    ] {
        let mut bridge = Bridge::start(&host);
        assert_eq!(bridge.initialize(asked)["result"]["protocolVersion"], answered, "asked {asked}");
        assert_eq!(bridge.finish(true).0, Some(0));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_input_during_initialize_does_not_wait_for_the_host() {
    let host = Host::start(Some(NEVER));
    let mut bridge = Bridge::start(&host);
    bridge.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#);
    until("the host is asked", || host.stub.instructions_asked.load(Ordering::SeqCst) == 1).await;
    let started = std::time::Instant::now();
    assert_eq!(bridge.finish(true).0, Some(0));
    assert!(started.elapsed().as_secs() < 3, "{:?}", started.elapsed());
}

/// The numbers in the arguments reach the host as written, however large.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn arguments_are_passed_on_as_the_vendor_wrote_them() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    let arguments = r#"{"a":0.1000000000000000055511151231257827,"z":123456789012345678901234567890}"#;
    bridge.send(&format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"echo","arguments":{arguments},"_meta":{{"progressToken":7}}}}}}"#
    ));
    let reply = bridge.reply();
    assert_eq!(reply["result"]["content"][0]["text"], format!("echo:{arguments}"), "{reply}");
    // What is not an object never reaches the host.
    for (id, arguments) in [(3, r#"[1,"a"]"#), (4, r#""text""#), (5, "null")] {
        bridge.send(&format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"echo","arguments":{arguments}}}}}"#));
        let reply = bridge.reply();
        assert_eq!(reply["id"], id, "{reply}");
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
    }
    assert_eq!(bridge.finish(true).0, Some(0));
}
