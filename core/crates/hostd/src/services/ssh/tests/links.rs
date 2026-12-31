//! A connection that stops working is given up, and a server gets no channel toward the client.

use std::sync::Arc;

use russh::client::Msg;
use russh::ChannelStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

use super::super::client::{Client, Report, KEEPALIVE_INTERVAL};
use super::super::connect::Kept;
use super::connect::to;
use super::server::{echo, relay, Fake, Flow, Options, Relay, PASSWORD as REMOTE_PASSWORD};
use super::*;

/// A client through a relay to `server`, held by the test itself: its end is then seen on the
/// clock the moment it happens. A forward would show it as the end of a socket, and the paused
/// clock runs on, from timer to timer, while the news of that is on its way.
async fn linked(fx: &Fixture, server: &Fake) -> (Relay, Client) {
    let relay = relay(server.port, Flow::Passing).await;
    let config = fx.save_with(to("db", relay.port), REMOTE_PASSWORD).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    let report = Arc::new(Report::new(None, Arc::clone(&fx.ssh.logger)));
    let Ok(client) = fx.ssh.attempt(config.id, &Kept::default(), |_| {}, &report).await else { panic!("no client") };
    (relay, client)
}

/// A channel to a port that echoes, after one round trip: the client has then read everything the
/// server had sent it.
async fn channel(client: &Client, port: u16) -> ChannelStream<Msg> {
    let mut stream = client.open_direct("127.0.0.1", port).await.unwrap().into_stream();
    stream.write_all(b"ping").await.unwrap();
    stream.read_exact(&mut [0; 4]).await.unwrap();
    stream
}

/// How long, on the paused clock, until the client has ended.
async fn given_up(client: &Client) -> Duration {
    let began = Instant::now();
    let ended = tokio::time::timeout(Duration::from_secs(3600), client.ended().cancelled_owned()).await;
    assert!(ended.is_ok(), "the connection was kept");
    began.elapsed()
}

#[tokio::test]
async fn a_server_that_stops_reading_is_given_up() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let (relay, client) = linked(&fx, &server).await;
    let port = echo().await;
    let mut busy = Vec::new();
    for _ in 0..8 {
        busy.push(channel(&client, port).await);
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
    // No bound on the time: the paused clock also counts while the buffers are still filling, as
    // far as its timers take it. That it ends at all is the write stall's doing: a task that waits
    // in a write sends no keepalive and counts none missed.
    given_up(&client).await;
}

#[tokio::test]
async fn a_server_that_answers_no_keepalive_is_given_up() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let (relay, client) = linked(&fx, &server).await;
    // Nothing is on its way after this: the count of unanswered keepalives runs from here.
    let _open = channel(&client, echo().await).await;
    relay.flow.send(Flow::Lost).unwrap();
    tokio::time::pause();
    assert!(given_up(&client).await <= KEEPALIVE_INTERVAL * 5);
}

#[tokio::test]
async fn a_server_opens_no_channel_toward_the_client() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let (_relay, client) = linked(&fx, &server).await;
    let _open = channel(&client, echo().await).await;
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
