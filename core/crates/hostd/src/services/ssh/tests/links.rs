//! A connection that stops working is given up, and a server gets no channel toward the client.

use std::net::SocketAddr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use super::super::client::KEEPALIVE_INTERVAL;
use super::super::tunnel::Forward;
use super::connect::to;
use super::server::{echo, relay, Fake, Flow, Options, Relay, PASSWORD as REMOTE_PASSWORD};
use super::*;

/// A forward through a relay to a server that echoes, and one connection over it.
async fn linked(fx: &Fixture) -> (Fake, Relay, Forward, TcpStream) {
    let server = Fake::start(Options::default()).await;
    let relay = relay(server.port, Flow::Passing).await;
    let config = fx.save_with(to("db", relay.port), REMOTE_PASSWORD).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    let port = u32::from(echo().await);
    let forward = fx.ssh.forward(&config.id, "", "127.0.0.1", port).await.unwrap();
    let stream = open(forward.address).await;
    (server, relay, forward, stream)
}

async fn open(address: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    stream.read_exact(&mut [0; 4]).await.unwrap();
    stream
}

/// How long, on the paused clock, until the host closes the connection.
async fn given_up(mut stream: TcpStream) -> Duration {
    let began = Instant::now();
    let drain = async { while matches!(stream.read(&mut [0; 4096]).await, Ok(1..)) {} };
    let ended = tokio::time::timeout(Duration::from_secs(3600), drain).await;
    assert!(ended.is_ok(), "the connection was kept");
    began.elapsed()
}

#[tokio::test]
async fn a_server_that_stops_reading_is_given_up() {
    let fx = Fixture::new().await;
    let (_server, relay, forward, idle) = linked(&fx).await;
    let mut busy = Vec::new();
    for _ in 0..8 {
        busy.push(open(forward.address).await);
    }
    relay.flow.send(Flow::Unread).unwrap();
    tokio::time::pause();
    // Together more than the buffers of the sockets take, each less than a channel may send.
    for mut stream in busy {
        tokio::spawn(async move {
            let _ = stream.write_all(&vec![0; 4 * 1024 * 1024]).await;
            std::future::pending::<()>().await;
        });
    }
    // Before the keepalives would have ended it, had they run.
    assert!(given_up(idle).await < KEEPALIVE_INTERVAL * 4);
}

#[tokio::test]
async fn a_server_that_answers_no_keepalive_is_given_up() {
    let fx = Fixture::new().await;
    let (_server, relay, _forward, idle) = linked(&fx).await;
    relay.flow.send(Flow::Lost).unwrap();
    // What the relay had passed on already arrives now, in real time. On the paused clock, which
    // runs ahead while bytes are still on their way, a late one starts the count of unanswered
    // keepalives again, some intervals later.
    tokio::time::sleep(Duration::from_millis(200)).await;
    tokio::time::pause();
    assert!(given_up(idle).await <= KEEPALIVE_INTERVAL * 5);
}

#[tokio::test]
async fn a_server_opens_no_channel_toward_the_client() {
    let fx = Fixture::new().await;
    let (server, _relay, _forward, _stream) = linked(&fx).await;
    let session = server.seen.sessions.lock().unwrap().pop().unwrap();
    let opened = async {
        [
            ("session", session.channel_open_session().await.is_ok()),
            ("direct-tcpip", session.channel_open_direct_tcpip("127.0.0.1", 1, "127.0.0.1", 1).await.is_ok()),
            ("forwarded-tcpip", session.channel_open_forwarded_tcpip("127.0.0.1", 1, "127.0.0.1", 1).await.is_ok()),
            ("direct-streamlocal", session.channel_open_direct_streamlocal("/socket").await.is_ok()),
            ("forwarded-streamlocal", session.channel_open_forwarded_streamlocal("/socket").await.is_ok()),
            ("agent", session.channel_open_agent().await.is_ok()),
            ("x11", session.channel_open_x11("127.0.0.1", 1).await.is_ok()),
        ]
    };
    let opened = tokio::time::timeout(Duration::from_secs(30), opened).await.unwrap();
    assert_eq!(opened.iter().filter(|(_, accepted)| *accepted).map(|(kind, _)| *kind).collect::<Vec<_>>(), [""; 0]);
}
