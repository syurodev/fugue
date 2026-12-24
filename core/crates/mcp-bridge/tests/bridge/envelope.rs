//! What the bridge does with the bytes of a line: arguments reach the host as written, and every request
//! that can be identified is answered.
use std::sync::atomic::Ordering;

use crate::harness::{until, Bridge, Host};
use serde_json::{json, Value};

fn call_line(id: u64, arguments: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"echo","arguments":{arguments},"_meta":{{"progressToken":7}}}}}}"#
    )
}

fn started() -> (Host, Bridge) {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.initialize("2025-06-18");
    (host, bridge)
}

/// Nothing is decoded and encoded again: what a JSON library cannot hold, or would rewrite, arrives as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn arguments_are_passed_on_as_the_vendor_wrote_them() {
    let (_host, mut bridge) = started();
    let deep = format!(r#"{{"deep":{}{}}}"#, "[".repeat(2000), "]".repeat(2000));
    for (id, arguments) in [
        (2, r#"{"z":123456789012345678901234567890,"a":0.1000000000000000055511151231257827}"#),
        (3, r#"{"t":"abc\ud83d"}"#),
        (4, &deep),
        (5, r#"{"$serde_json::private::Number":"1"}"#),
        (6, r#"{"big":1e400}"#),
        (7, r#"{"k":1,"k":2}"#),
    ] {
        bridge.send(&call_line(id, arguments));
        let reply = bridge.reply();
        assert_eq!(reply["id"], id, "{reply}");
        assert_eq!(reply["result"]["content"][0]["text"], format!("echo:{arguments}"), "{reply}");
    }
    // Bytes that are not UTF-8 are replaced.
    let mut line = call_line(8, "{\"t\":\"?\"}").into_bytes();
    let at = line.iter().position(|b| *b == b'?').unwrap();
    line[at] = 0xff;
    line.push(b'\n');
    assert!(bridge.send_bytes(&line));
    assert_eq!(bridge.reply()["result"]["content"][0]["text"], "echo:{\"t\":\"\u{fffd}\"}");
    assert_eq!(bridge.finish(true).0, Some(0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_that_cannot_be_served_is_still_answered() {
    let (_host, mut bridge) = started();
    for (line, id, code) in [
        (call_line(2, r#"[1,"a"]"#), json!(2), -32602),
        (call_line(3, r#""text""#), json!(3), -32602),
        (call_line(4, "null"), json!(4), -32602),
        (r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"echo","_meta":{"x":"\ud83d"}}}"#.to_owned(), json!(5), -32602),
        (r#"{"jsonrpc":"2.0","id":"s","method":"tools/list","params":7}"#.to_owned(), json!("s"), -32600),
        (r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#.to_owned(), Value::Null, -32600),
        (r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#.to_owned(), Value::Null, -32600),
        (r#"[{"jsonrpc":"2.0","id":6,"method":"ping"}]"#.to_owned(), Value::Null, -32600),
        (r#"{"jsonrpc":"2.0"}"#.to_owned(), Value::Null, -32600),
    ] {
        bridge.send(&line);
        let reply = bridge.reply();
        // MCP has no null id: an error for a request whose id cannot be read carries none.
        assert_eq!(reply.get("id"), (!id.is_null()).then_some(&id), "{line}: {reply}");
        assert_eq!(reply["error"]["code"], code, "{line}: {reply}");
    }
    assert_eq!(bridge.finish(true).0, Some(0));
}

/// The schema keeps the order its author gave it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_schema_keeps_its_order() {
    let (_host, mut bridge) = started();
    bridge.send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let line = bridge.reply_line();
    assert!(line.contains(r#""inputSchema":{"type":"object","required":["a"],"properties":{"z":{},"a":{}}}"#), "{line}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reused_id_gets_every_answer_and_one_cancel_stops_both() {
    let (host, mut bridge) = started();
    bridge.call(7, "held");
    bridge.call(7, "held");
    until("both calls reach the host", || host.stub.held_started.load(Ordering::SeqCst) == 2).await;
    host.stub.release.add_permits(2);
    assert_eq!([bridge.reply()["id"].clone(), bridge.reply()["id"].clone()], [json!(7), json!(7)]);

    bridge.call(8, "held");
    bridge.call(8, "held");
    until("both calls reach the host", || host.stub.held_started.load(Ordering::SeqCst) == 4).await;
    let dropped = host.stub.held_dropped.load(Ordering::SeqCst);
    bridge.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":8}}"#);
    until("the host sees both cancels", || host.stub.held_dropped.load(Ordering::SeqCst) == dropped + 2).await;
    bridge.send(r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#);
    assert_eq!(bridge.reply()["id"], 9);
    assert_eq!(bridge.finish(true).0, Some(0));
}

/// The bridge asks the vendor nothing, so a response is noise, also before `initialize`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_response_from_the_vendor_is_ignored() {
    let host = Host::start(None);
    let mut bridge = Bridge::start(&host);
    bridge.send(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#);
    bridge.send(r#"{"jsonrpc":"2.0","id":9,"error":{"code":1,"message":"m"}}"#);
    assert_eq!(bridge.initialize("2025-06-18")["id"], 1);
    assert_eq!(bridge.finish(true).0, Some(0));
}
