use std::process::Command;

use super::transport::hold_as_linux_does;
use super::*;

/// 64 KiB messages for as long as they are taken, counted in `produced`.
pub(super) fn flood(produced: Arc<AtomicU64>) -> BoxEventStream<BytesValue> {
    Box::pin(futures::stream::unfold(produced, |produced| async move {
        produced.fetch_add(1, Ordering::SeqCst);
        let message = BytesValue { value: vec![b'x'; 64 << 10], ..Default::default() };
        Some((Ok(message), produced))
    }))
}

/// A `StringValue` of exactly `size` bytes in protobuf: a tag, a length of four bytes, the text.
fn proto_of(size: usize) -> Vec<u8> {
    let mut length = size - 5;
    let mut out = vec![0x0a];
    for _ in 0..3 {
        out.push((length & 0x7f) as u8 | 0x80);
        length >>= 7;
    }
    out.push(length as u8);
    out.resize(size, b'a');
    out
}

/// The same in JSON, padded with white space to `size` bytes.
fn json_of(size: usize) -> Vec<u8> {
    let mut out = format!("\"{}\"", "a".repeat(size - 16)).into_bytes();
    out.resize(size, b' ');
    out
}

/// `plain` as the system's `gzip` writes it, by way of a file in `dir`.
// A test process adopts no orphans, so a child it waits for itself is not taken from it.
#[allow(clippy::disallowed_methods)]
fn gzip(dir: &std::path::Path, plain: &[u8]) -> Vec<u8> {
    let file = dir.join("plain");
    std::fs::write(&file, plain).unwrap();
    let out = Command::new("gzip").arg("-c").arg(&file).output().unwrap();
    assert!(out.status.success());
    out.stdout
}

/// The status line and the body of one call; the reply is cut at 128 KiB.
async fn post(server: &Server, method: &str, headers: &str, body: &[u8]) -> (String, String) {
    let client = server.dial().await;
    let (mut read, mut write) = client.into_split();
    let head = format!("POST /p.S/{method} HTTP/1.1\r\nHost: f\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n", body.len());
    let body = body.to_vec();
    // Beside the read: a refused body may be answered before it is all taken.
    let writer = tokio::spawn(async move {
        if write.write_all(head.as_bytes()).await.is_ok() {
            let _ = write.write_all(&body).await;
        }
        write
    });
    let (mut reply, mut buf) = (Vec::new(), [0u8; 4096]);
    while reply.len() < 128 << 10 {
        match tokio::time::timeout(Duration::from_secs(20), read.read(&mut buf)).await.unwrap() {
            Ok(n) if n > 0 => reply.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    writer.abort();
    let text = String::from_utf8_lossy(&reply).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or_else(|| panic!("{method}: {text:?}"));
    (head.lines().next().unwrap().to_owned(), body.to_owned())
}

const PROTO: &str = "Content-Type: application/proto\r\n";
const JSON: &str = "Content-Type: application/json\r\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_message_at_the_limit_is_taken_and_one_byte_more_is_refused() {
    let server = Server::start("sizes", true, |b| b);
    for (method, limit) in [("M", 4 << 20), ("Large", 8 << 20)] {
        for (codec, body) in [(PROTO, proto_of as fn(usize) -> Vec<u8>), (JSON, json_of)] {
            let (status, _) = post(&server, method, codec, &body(limit)).await;
            assert_eq!(status, "HTTP/1.1 200 OK", "{method} {codec} at the limit");
            let (status, answer) = post(&server, method, codec, &body(limit + 1)).await;
            assert_eq!(status, "HTTP/1.1 429 Too Many Requests", "{method} {codec} past the limit");
            assert!(answer.contains(r#""code":"resource_exhausted""#), "{answer}");
        }
    }
    server.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn gzip_is_taken_up_to_the_limit_and_zstd_is_not_taken() {
    let server = Server::start("gzip", true, |b| b);
    let gzipped = format!("{PROTO}Content-Encoding: gzip\r\nAccept-Encoding: identity\r\n");
    let (status, answer) = post(&server, "M", &gzipped, &gzip(&server.dir, &proto_of(64 << 10))).await;
    assert_eq!(status, "HTTP/1.1 200 OK", "{answer}");
    // The lossy text of a length that is not UTF-8 is a few bytes longer than what was sent.
    assert!(answer.len() >= 64 << 10 && answer.contains(&"a".repeat(32 << 10)), "the echo of {} bytes", answer.len());
    // A few dozen KiB that open into 64 MiB: the limit is on what they open into.
    let bomb = gzip(&server.dir, &proto_of(64 << 20));
    assert!(bomb.len() < 1 << 20, "{}", bomb.len());
    let (status, answer) = post(&server, "M", &gzipped, &bomb).await;
    assert!(answer.contains(r#""code":"resource_exhausted""#), "{status} {answer}");
    let zstd = format!("{PROTO}Content-Encoding: zstd\r\n");
    let (status, answer) = post(&server, "M", &zstd, &[0x28, 0xb5, 0x2f, 0xfd]).await;
    assert!(answer.contains(r#""code":"unimplemented""#), "{status} {answer}");
    server.stop().await.unwrap();
}

#[tokio::test]
async fn the_head_of_a_request_and_the_streams_of_a_connection_are_bounded() {
    let server = Server::start("head", true, |b| b);
    let big = format!("{PROTO}X-Big: {}\r\n", "a".repeat(32 << 10));
    let (status, _) = post(&server, "M", &big, &[]).await;
    assert!(status.starts_with("HTTP/1.1 431 "), "{status}");

    let mut client = server.dial().await;
    client.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0").await.unwrap();
    let mut head = [0u8; 9];
    client.read_exact(&mut head).await.unwrap();
    assert_eq!(head[3], 4, "the first frame is the settings");
    let mut settings = vec![0u8; usize::from(head[2])];
    client.read_exact(&mut settings).await.unwrap();
    let setting = |id: u8| {
        let found = settings.as_chunks::<6>().0.iter().find(|s| s[..2] == [0, id]);
        found.map(|s| u32::from_be_bytes([s[2], s[3], s[4], s[5]]))
    };
    // MAX_CONCURRENT_STREAMS and MAX_HEADER_LIST_SIZE.
    assert_eq!((setting(3), setting(6)), (Some(250), Some(16 << 10)));
    server.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_that_come_and_go_leave_nothing_behind() {
    let server = Server::start("churn", true, |b| b);
    let tasks = || tokio::runtime::Handle::current().metrics().num_alive_tasks();
    let before = tasks();
    // Many times the cap: a place that is not given back ends this.
    let count = 4 * crate::MAX_CONNECTIONS;
    for at in 0..count {
        let mut client = server.dial().await;
        assert!(call_http1(&mut client).await, "connection {at}");
    }
    until("every connection is closed", || server.hooks.closed.load(Ordering::SeqCst) == count).await;
    until("their tasks are gone", || tasks() <= before).await;
    server.stop().await.unwrap();
}

/// A peer that reads nothing costs one message for each stream and what the socket takes.
#[tokio::test(flavor = "multi_thread")]
async fn streams_nobody_reads_are_not_produced_into_memory() {
    const STREAMS: u64 = 200;
    let server = Server::start("unread", true, |b| b);
    let mut client = server.dial().await;
    hold_as_linux_does(&client);
    // The largest windows: only the socket and the pacing hold the messages back.
    let mut out = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
    out.extend([0, 0, 6, 4, 0, 0, 0, 0, 0, 0, 4, 0x7f, 0xff, 0xff, 0xff]);
    out.extend([0, 0, 4, 8, 0, 0, 0, 0, 0, 0x7f, 0xff, 0, 0]);
    let path = "/p.S/Flood";
    let mut block = vec![0x83, 0x86, 0x04, path.len() as u8];
    block.extend(path.as_bytes());
    block.extend([0x01, 1, b'f', 0x0f, 0x10, 25]);
    block.extend(b"application/connect+proto");
    for stream in 0..STREAMS {
        let id = (2 * stream as u32 + 1).to_be_bytes();
        out.extend([0, 0, block.len() as u8, 1, 0x4]);
        out.extend(id);
        out.extend(&block);
        // One DATA frame that ends the stream: the envelope of an empty message.
        out.extend([0, 0, 5, 0, 0x1]);
        out.extend(id);
        out.extend([0; 5]);
    }
    client.write_all(&out).await.unwrap();
    let produced = || server.waiting.load(Ordering::SeqCst);
    until("every stream has begun", || produced() >= STREAMS).await;
    let mut last = 0;
    while last != produced() {
        last = produced();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(last <= STREAMS + 50, "{last} messages for {STREAMS} streams that nobody reads");
    }
    drop(client);
    server.stop().await.unwrap();
}
