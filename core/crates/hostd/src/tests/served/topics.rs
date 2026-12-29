//! `Subscribe` over the socket: the snapshot a topic opens with, the events after a cursor, and
//! the end a drain gives every stream; and the status a client compares a cursor with.

use base64::Engine as _;
use serde_json::{json, Value};
use tokio::io::AsyncReadExt as _;
use tokio::net::UnixStream;

use super::*;

const APP: &str = "CLIENT_KIND_APP";

/// A stream the host has begun to answer: what was read of it, and the rest to come.
pub(super) struct Subscribed {
    stream: UnixStream,
    read: Vec<u8>,
}

impl Subscribed {
    /// Reads on until `done` of all that has arrived.
    async fn read_until(&mut self, what: &str, done: impl Fn(&[u8]) -> bool) {
        while !done(&self.read) {
            let read = tokio::time::timeout(DEADLINE, self.stream.read_buf(&mut self.read)).await;
            assert!(matches!(read, Ok(Ok(1..))), "{what} did not arrive");
        }
    }

    /// Reads on until `count` events have arrived: what was published is then delivered, and
    /// the next write cannot take its place in the queue.
    pub(super) async fn arrived(&mut self, count: usize) {
        let marker = br#"{"event":"#;
        let events = |read: &[u8]| read.windows(marker.len()).filter(|window| window == marker).count();
        self.read_until("an event", |read| events(read) >= count).await;
    }
}

/// Subscribes and waits for the head of the answer, which the host gives once it has the
/// subscriber: nothing done after this is missed.
pub(super) async fn subscribed(mut stream: UnixStream, request: &str) -> Subscribed {
    let envelope = super::callers::envelope(request);
    let procedure = "fugue.host.v1.HostService/Subscribe";
    super::callers::send(&mut stream, procedure, "application/connect+json", "", &envelope).await;
    let mut subscribed = Subscribed { stream, read: Vec::new() };
    subscribed.read_until("the answer", |read| read.windows(4).any(|window| window == b"\r\n\r\n")).await;
    subscribed
}

pub(super) async fn subscribe(host: &Host, request: &str) -> Subscribed {
    subscribed(super::callers::hello(host, Some(APP)).await, request).await
}

/// Every message of the stream, to the end the host gives it.
pub(super) async fn messages(Subscribed { mut stream, read: mut all }: Subscribed) -> Vec<Value> {
    let read = tokio::time::timeout(DEADLINE, stream.read_to_end(&mut all)).await;
    assert!(matches!(read, Ok(Ok(_))), "the stream did not end");
    let head = all.windows(4).position(|window| window == b"\r\n\r\n").unwrap();
    let (mut rest, mut body) = (&all[head + 4..], Vec::new());
    loop {
        let line = rest.windows(2).position(|window| window == b"\r\n").unwrap();
        let length = usize::from_str_radix(std::str::from_utf8(&rest[..line]).unwrap(), 16).unwrap();
        if length == 0 {
            break;
        }
        body.extend_from_slice(&rest[line + 2..][..length]);
        rest = &rest[line + 2 + length + 2..];
    }
    // An envelope is a flag byte, a length and the message; the flag 2 is the transport's own end.
    let (mut body, mut found) = (body.as_slice(), Vec::new());
    while let [flag, a, b, c, d, after @ ..] = body {
        let (message, next) = after.split_at(u32::from_be_bytes([*a, *b, *c, *d]) as usize);
        if *flag == 0 {
            found.push(serde_json::from_slice(message).unwrap());
        }
        body = next;
    }
    found
}

pub(super) fn decoded(field: &Value) -> Value {
    let bytes = base64::engine::general_purpose::STANDARD.decode(field.as_str().unwrap()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn call(host: &Host, method: &str, request: Value) -> Value {
    super::memory_rpc::accepted(host, "fugue.host.v1.HostService/", method, &request).await
}

/// What a subscriber of `request` is told while a CLI joins and the host then drains.
async fn told(request: &str) -> Vec<Value> {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    let stream = subscribe(&host, request).await;
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    // A different number of each kind, so that no count can pass for another.
    let mut others = Vec::new();
    for (kind, count) in [(hostpb::ClientKind::CLIENT_KIND_TUI, 2), (hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND, 4)] {
        for _ in 0..count {
            others.push(host.client(kind).await);
        }
    }
    let status = call(&host, "HostStatus", json!({})).await;
    assert_eq!(
        [&status["hostVersion"], &status["incarnationId"], &status["supportedApiVersions"]],
        [&json!(crate::state::HOST_VERSION), &json!("boot"), &json!(["v1"])]
    );
    // The apps: the one of the test, the subscriber and the one that asks.
    assert_eq!(status["clients"], json!({ "tui": 2, "cli": 1, "app": 3, "appBackground": 4, "total": 10 }));
    call(&host, "Shutdown", json!({ "commandId": "d" })).await;
    let messages = messages(stream).await;
    drop((app, cli, others));
    host.stop().await;
    messages
}

/// `sequence type payload` of each event.
pub(super) fn events(messages: &[Value]) -> Vec<(u64, String, Value)> {
    let events = messages.iter().filter_map(|message| message.get("event"));
    let of = |event: &Value| {
        let sequence = event["sequence"].as_str().unwrap().parse().unwrap();
        (sequence, event["type"].as_str().unwrap().to_owned(), decoded(&event["payload"]))
    };
    events.map(of).collect()
}

/// The events of the `host` topic a drain ends with, and the CLI counted on the way.
fn assert_counted_and_drained(events: &[(u64, String, Value)]) {
    assert!(events.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "{events:?}");
    let joined = |(_, kind, payload): &(u64, String, Value)| kind == "host.clients" && payload["clients"]["CLI"] == 1;
    assert!(events.iter().any(joined), "{events:?}");
    let (_, kind, payload) = events.last().unwrap();
    assert_eq!((kind.as_str(), payload), ("host.draining", &json!({ "reason": "shutdown" })));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_topic_opens_with_its_counts_and_ends_when_the_host_drains() {
    let messages = told(r#"{"topic":"host"}"#).await;
    let snapshot = &messages.first().unwrap()["snapshot"];
    assert_eq!(snapshot["incarnationId"], "boot");
    let state = decoded(&snapshot["state"]);
    let counts = json!({ "TUI": 0, "CLI": 0, "App": 2, "AppBackground": 0, "Total": 2 });
    assert_eq!(state, json!({ "clients": counts, "draining": false }));
    assert_eq!(messages.last().unwrap(), &json!({ "end": {} }));
    let events = events(&messages);
    assert_eq!(events[0].0, snapshot["sequence"].as_str().unwrap().parse::<u64>().unwrap() + 1);
    assert_counted_and_drained(&events);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_is_answered_with_what_came_after_it_and_no_snapshot() {
    for seen in [0, 1] {
        let cursor = format!(r#"{{"topic":"host","incarnationId":"boot","sequence":"{seen}"}}"#);
        let messages = told(&format!(r#"{{"topic":"host","cursor":{cursor}}}"#)).await;
        assert!(messages.iter().all(|message| message.get("snapshot").is_none()), "{messages:?}");
        assert_eq!(messages.last().unwrap(), &json!({ "end": {} }));
        let events = events(&messages);
        assert_eq!(events[0].0, seen + 1);
        assert_counted_and_drained(&events);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_that_missed_nothing_is_resumed_without_a_snapshot() {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    // The subscriber joins first: its own join is what it has already seen.
    let stream = super::callers::hello(&host, Some(APP)).await;
    let seen = host.core.hub.sequence("host");
    let request = format!(r#"{{"topic":"host","cursor":{{"topic":"host","incarnationId":"boot","sequence":"{seen}"}}}}"#);
    let stream = subscribed(stream, &request).await;
    call(&host, "Shutdown", json!({ "commandId": "d" })).await;
    let messages = messages(stream).await;
    assert!(messages.iter().all(|message| message.get("snapshot").is_none()), "{messages:?}");
    assert_eq!(events(&messages)[0].0, seen + 1);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_interaction_topic_opens_empty_and_ends_when_the_host_drains() {
    let messages = told(r#"{"topic":"interaction"}"#).await;
    let snapshot = &messages.first().unwrap()["snapshot"];
    assert_eq!((decoded(&snapshot["state"]), &snapshot["incarnationId"]), (json!([]), &json!("boot")));
    assert_eq!(messages[1..], [json!({ "end": {} })]);
}
