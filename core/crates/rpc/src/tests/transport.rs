use super::*;

#[tokio::test]
async fn a_request_outlasting_the_grace_is_answered_during_the_drain() {
    let server = Server::start("slow", true, |b| b);
    let mut client = server.dial().await;
    client.write_all(&h2_call("Slow")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.shutdown.trigger(false);
    let mut reply = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), client.read_to_end(&mut reply)).await.unwrap().unwrap();
    assert!(data_bytes(&reply).2, "the connection was dropped before the answer: {} bytes", reply.len());
    server.stop().await.unwrap();
}

/// The DATA bytes in a run of HTTP/2 frames, the streams reset, and whether a stream ended.
fn data_bytes(mut frames: &[u8]) -> (usize, usize, bool) {
    let (mut total, mut reset, mut ended) = (0, 0, false);
    while frames.len() >= 9 {
        let len = u32::from_be_bytes([0, frames[0], frames[1], frames[2]]) as usize;
        if frames.len() < 9 + len {
            break;
        }
        match frames[3] {
            0 => total += len,
            3 => reset += 1,
            _ => {}
        }
        ended |= frames[3] <= 1 && frames[4] & 1 == 1;
        frames = &frames[9 + len..];
    }
    (total, reset, ended)
}

/// What a Unix socket takes unread on Linux. macOS takes 8 KiB, which holds back the calls before
/// the server has read them all, so there both ends are given as much as Linux gives.
#[cfg(target_os = "macos")]
pub(super) fn hold_as_linux_does(socket: impl std::os::fd::AsFd) {
    rustix::net::sockopt::set_socket_send_buffer_size(socket, 212_992).unwrap();
}

#[cfg(not(target_os = "macos"))]
pub(super) fn hold_as_linux_does(_: impl std::os::fd::AsFd) {}

/// Makes `calls` calls on a connection of its own and reads nothing.
async fn call_and_ignore(server: &Server, calls: u32) -> UnixStream {
    let mut client = server.dial().await;
    hold_as_linux_does(&client);
    // The largest stream and connection windows: only the socket holds the answers back.
    let mut out = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
    out.extend([0, 0, 6, 4, 0, 0, 0, 0, 0, 0, 4, 0x7f, 0xff, 0xff, 0xff]);
    out.extend([0, 0, 4, 8, 0, 0, 0, 0, 0, 0x7f, 0xff, 0, 0]);
    client.write_all(&out).await.unwrap();
    let one = h2_call("Small");
    let mut sent = 0;
    while sent < calls {
        let mut out = Vec::new();
        for i in sent..(sent + 100).min(calls) {
            let mut call = one[24 + 9..].to_vec();
            call[5..9].copy_from_slice(&(2 * i + 1).to_be_bytes());
            out.extend(call);
        }
        client.write_all(&out).await.unwrap();
        sent += 100;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    client
}

/// Answers small enough for h2 to copy into its write buffer, which drops the chunk, and the
/// request's in-flight count, before they are written. Loss needs what the socket cannot take to
/// fit that buffer, so the connections ask for different amounts, one buffer apart.
#[tokio::test]
async fn finished_responses_reach_a_peer_with_a_full_socket_at_shutdown() {
    // An accepted socket takes the buffer sizes of the listener where they matter.
    let server =
        Server::start_as("backlog", true, |b| b.drain_timeout(Duration::from_secs(20)), |bound| hold_as_linux_does(&bound.listener));
    let mut clients = Vec::new();
    for calls in (800..=2400).step_by(80) {
        clients.push((calls, call_and_ignore(&server, calls).await));
    }
    server.shutdown.trigger(false);
    // Past the grace, with nothing read yet.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    // Read side by side: each connection lingers for the grace after it is read out.
    let readers: Vec<_> = clients
        .into_iter()
        .map(|(calls, mut client)| {
            tokio::spawn(async move {
                let mut reply = Vec::new();
                tokio::time::timeout(Duration::from_secs(10), client.read_to_end(&mut reply)).await.unwrap().unwrap();
                let (bytes, reset, _) = data_bytes(&reply);
                // Each answer is the string behind its tag and length byte. A call past the
                // stream cap is reset.
                assert_eq!(bytes, (calls as usize - reset) * (SMALL_BYTES + 2), "{calls} calls");
            })
        })
        .collect();
    for reader in readers {
        reader.await.unwrap();
    }
    server.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_http1_handler_does_not_hold_serve_past_the_straggler_timeout() {
    let server = Server::start("stuck1", true, |b| b.drain_timeout(Duration::from_millis(50)).straggler_timeout(Duration::from_millis(50)));
    let mut client = server.dial().await;
    let head = b"POST /p.S/Block HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 0\r\n\r\n";
    client.write_all(head).await.unwrap();
    let block = Arc::clone(&server.block);
    until("the handler starts", || block.load(Ordering::SeqCst) == 1).await;
    let unblock = server.unblock.clone();
    let stopped = tokio::time::timeout(Duration::from_secs(5), server.stop()).await.unwrap();
    assert_eq!(stopped.unwrap_err().code(), ErrorCode::Unavailable);
    unblock.send(()).unwrap();
}

#[tokio::test]
async fn an_idle_keep_alive_connection_has_no_head_timeout() {
    let server = Server::start("keepalive", true, |b| b);
    let mut client = server.dial().await;
    assert!(call_http1(&mut client).await);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3600)).await;
    tokio::time::resume();
    tokio::task::yield_now().await;
    assert!(call_http1(&mut client).await, "a leased connection idle for an hour was closed");
    server.stop().await.unwrap();
}

/// Posts `len` bytes of a `claimed` byte body to the echo method and returns the answer, if any.
async fn post(client: &mut UnixStream, claimed: usize, len: usize) -> String {
    let head = format!("POST /p.S/M HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: {claimed}\r\n\r\n");
    client.write_all(head.as_bytes()).await.unwrap();
    // One StringValue filling the body: tag, two length bytes, the string.
    let text = claimed - 3;
    let mut body = vec![0x0a, (text & 0x7f) as u8 | 0x80, (text >> 7) as u8];
    body.resize(len, b'a');
    client.write_all(&body).await.unwrap();
    if len < claimed {
        return String::new();
    }
    let mut reply = [0u8; 512];
    let n = tokio::time::timeout(Duration::from_secs(5), client.read(&mut reply)).await.unwrap().unwrap();
    String::from_utf8_lossy(&reply[..n]).into_owned()
}

#[tokio::test]
async fn request_bytes_are_bounded_across_connections_and_given_back() {
    let server = Server::start("budget", true, |b| b.request_budget(8 << 10));
    let mut holding = server.dial().await;
    post(&mut holding, 8000, 7999).await;
    let mut refused = String::new();
    for _ in 0..200 {
        refused = post(&mut server.dial().await, 8000, 8000).await;
        if refused.contains("resource_exhausted") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(refused.contains("resource_exhausted"), "{refused}");
    assert!(post(&mut server.dial().await, 100, 100).await.starts_with("HTTP/1.1 200"), "a small request is free");
    drop(holding);
    let mut again = String::new();
    for _ in 0..200 {
        again = post(&mut server.dial().await, 8000, 8000).await;
        if again.starts_with("HTTP/1.1 200") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(again.starts_with("HTTP/1.1 200"), "the budget was not given back: {again}");
    server.stop().await.unwrap();
}

#[tokio::test]
async fn a_stream_is_measured_in_the_codec_its_content_type_names() {
    let server = Server::start("codec", true, |b| b);
    for (content_type, refused) in [("application/connect+proto", false), ("application/connect+json", true)] {
        let body: &[u8] = if refused { b"\0\0\0\0\x02\"\"" } else { b"\0\0\0\0\0" };
        let mut client = server.dial().await;
        let head = format!(
            "POST /p.S/Stream HTTP/1.1\r\nHost: f\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        client.write_all(head.as_bytes()).await.unwrap();
        client.write_all(body).await.unwrap();
        let mut reply = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut reply)).await.unwrap().unwrap();
        let reply = String::from_utf8_lossy(&reply);
        assert_eq!(reply.contains("resource_exhausted"), refused, "{content_type}: {reply}");
    }
    server.stop().await.unwrap();
}

#[tokio::test]
async fn a_request_stays_charged_until_its_response_is_written() {
    let server = Server::start("charged", true, |b| b.request_budget(8 << 10));
    // A response far larger than the socket buffer, and nobody reads it.
    let mut unread = server.dial().await;
    let mut request = vec![0x0a, 0xbd, 0x3e];
    request.resize(8000, b'a');
    unread
        .write_all(b"POST /p.S/Huge HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\nContent-Length: 8000\r\n\r\n")
        .await
        .unwrap();
    unread.write_all(&request).await.unwrap();
    // Long past the handler's return.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = post(&mut server.dial().await, 8000, 8000).await;
    assert!(answer.contains("resource_exhausted"), "{answer}");
    drop(unread);
    server.stop().await.unwrap();
}

#[tokio::test]
async fn the_receive_windows_are_small() {
    let server = Server::start("windows", true, |b| b);
    let mut client = server.dial().await;
    client.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0").await.unwrap();
    let (mut reply, mut stream, mut connection) = (Vec::new(), None, None);
    while stream.is_none() || connection.is_none() {
        let mut buf = [0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(5), client.read(&mut buf)).await.unwrap().unwrap();
        assert!(n > 0, "closed: {reply:?}");
        reply.extend_from_slice(&buf[..n]);
        let mut frames = &reply[..];
        while frames.len() >= 9 {
            let len = u32::from_be_bytes([0, frames[0], frames[1], frames[2]]) as usize;
            let Some(payload) = frames.get(9..9 + len) else { break };
            if frames[3] == 4 {
                // INITIAL_WINDOW_SIZE is setting 4.
                stream = payload
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .find(|s| s[..2] == [0, 4])
                    .map(|s| u32::from_be_bytes([s[2], s[3], s[4], s[5]]))
                    .or(stream);
            } else if frames[3] == 8 && frames[5..9] == [0; 4] {
                connection = Some(u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]));
            }
            frames = &frames[9 + len..];
        }
    }
    // The connection window starts at the protocol's 65,535 and is raised from there.
    assert_eq!((stream, connection), (Some(64 << 10), Some((256 << 10) - 65_535)));
    server.stop().await.unwrap();
}
