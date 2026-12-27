//! The forwards other modules open: what they reach, what they share and what closes them.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::super::tunnel::{Forward, MAX_CHANNELS};
use super::connect::to;
use super::server::{echo, ed25519, flood, Fake, Options, PASSWORD as REMOTE_PASSWORD};
use super::*;

/// A bound so that a broken tunnel fails a test instead of hanging it. No test measures time.
const PATIENCE: Duration = Duration::from_secs(30);

async fn trusted(fx: &Fixture, server: &Fake, draft: Draft) -> Config {
    let config = fx.save_with(draft, REMOTE_PASSWORD).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap()
}

async fn forward(fx: &Fixture, config: &Config, port: u16) -> Forward {
    fx.ssh.forward(&config.id, "", "127.0.0.1", u32::from(port)).await.unwrap()
}

/// Sends through `stream` and reads the echo.
async fn ping(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(b"ping").await?;
    let mut answer = [0; 4];
    tokio::time::timeout(PATIENCE, stream.read_exact(&mut answer)).await.unwrap()?;
    assert_eq!(&answer, b"ping");
    Ok(())
}

async fn open(address: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(address).await.unwrap();
    ping(&mut stream).await.unwrap();
    stream
}

/// Reads to the end of a connection that the host closes.
async fn ended(mut stream: TcpStream) {
    let drain = async { while matches!(stream.read(&mut [0; 4096]).await, Ok(1..)) {} };
    tokio::time::timeout(PATIENCE, drain).await.unwrap();
}

/// Waits until nothing listens at `address`.
async fn closed(address: SocketAddr) {
    let refused = async {
        while TcpStream::connect(address).await.is_ok() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(PATIENCE, refused).await.unwrap();
}

#[tokio::test]
async fn the_forwards_of_a_configuration_share_one_client_on_loopback() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let (first, second) = (forward(&fx, &config, target).await, forward(&fx, &config, target).await);
    assert!(first.address.ip().is_loopback() && second.address.ip().is_loopback() && first.address != second.address);
    let one = open(first.address).await;
    let mut two = open(second.address).await;
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 1);
    assert_eq!(server.seen.asked.lock().unwrap()[0], ("127.0.0.1".to_owned(), u32::from(target)));

    // What a server opens on its own is refused.
    let session = server.seen.sessions.lock().unwrap()[0].clone();
    assert!(session.channel_open_session().await.is_err());
    assert!(session.channel_open_agent().await.is_err());
    assert!(session.channel_open_forwarded_tcpip("127.0.0.1", 1, "127.0.0.1", 1).await.is_err());

    let address = first.address;
    drop(first);
    closed(address).await;
    ended(one).await;
    ping(&mut two).await.unwrap();
}

#[tokio::test]
async fn a_forward_is_refused_like_a_connection() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let config = fx.save_with(to("db", server.port), REMOTE_PASSWORD).await.unwrap();
    let refusal = |result: Result<Forward, Error>| {
        let error = result.map(drop).unwrap_err();
        fugue_platform::errcode::expose(&error)
    };
    let (code, message) = refusal(fx.ssh.forward(&config.id, "", "127.0.0.1", 80).await);
    assert_eq!((code, message.as_str()), (Code::SSHHostKeyUnknown, "forward ssh port"));
    assert_eq!(refusal(fx.ssh.forward(&config.id, "", "-oProxyCommand", 80).await).0, Code::SSHInvalidConfig);
    assert_eq!(refusal(fx.ssh.forward(&config.id, "", "127.0.0.1", 0).await).0, Code::SSHInvalidConfig);
    let private = fx.save_with(Draft { port: u32::from(server.port), ..in_workspace("w", WORKSPACE) }, "p").await.unwrap();
    assert_eq!(refusal(fx.ssh.forward(&private.id, "other", "127.0.0.1", 80).await).0, Code::SSHNotFound);
    fx.vault.lock();
    assert_eq!(refusal(fx.ssh.forward(&config.id, "", "127.0.0.1", 80).await).0, Code::FailedPrecondition);
}

#[tokio::test]
async fn a_configuration_copies_a_bounded_number_of_connections() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let (first, second) = (forward(&fx, &config, target).await, forward(&fx, &config, target).await);
    let mut streams = Vec::new();
    // The bound is for the configuration, across its forwards.
    for n in 0..MAX_CHANNELS {
        streams.push(open(if n % 2 == 0 { first.address } else { second.address }).await);
    }
    ended(TcpStream::connect(first.address).await.unwrap()).await;
    // A place that is given back is taken again.
    drop(streams.pop());
    let again = async {
        loop {
            let mut stream = TcpStream::connect(second.address).await.unwrap();
            let mut answer = [0; 4];
            if stream.write_all(b"ping").await.is_ok() && stream.read_exact(&mut answer).await.is_ok() {
                break;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(PATIENCE, again).await.unwrap();
}

#[tokio::test]
async fn a_lock_closes_every_tunnel() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let open_forward = forward(&fx, &config, target).await;
    let stream = open(open_forward.address).await;
    fx.vault.lock();
    ended(stream).await;
    closed(open_forward.address).await;
}

#[tokio::test]
async fn a_change_of_what_a_client_is_made_from_closes_it() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let bastion = Fake::start(Options { keys: vec![ed25519(2)], ..Options::default() }).await;
    let jump = trusted(&fx, &bastion, to("bastion", bastion.port)).await;
    let through = Draft { proxy_jump_id: jump.id.clone(), ..to("db", server.port) };
    let config = trusted(&fx, &server, through).await;
    let open_forward = forward(&fx, &config, target).await;
    let mut stream = open(open_forward.address).await;

    // A new name changes nothing about the client, of the configuration or of its jump.
    let renamed = fx.save(Draft { name: "renamed".to_owned(), ..edit(&config) }).await.unwrap();
    let jump = fx.save(Draft { name: "bastion 2".to_owned(), ..edit(&jump) }).await.unwrap();
    ping(&mut stream).await.unwrap();
    // The jump's user does.
    fx.save(Draft { user: "other".to_owned(), ..edit(&jump) }).await.unwrap();
    ended(stream).await;
    closed(open_forward.address).await;
    drop(renamed);
}

#[tokio::test]
async fn a_delete_closes_the_client() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let open_forward = forward(&fx, &config, target).await;
    let stream = open(open_forward.address).await;
    fx.ssh.delete(config.id.clone(), String::new(), false).await.unwrap();
    ended(stream).await;
    closed(open_forward.address).await;
}

#[tokio::test]
async fn a_dropped_client_is_connected_again_once() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let open_forward = forward(&fx, &config, target).await;
    let old = open(open_forward.address).await;
    server.drop_sessions().await;
    ended(old).await;
    let again = async {
        loop {
            let mut stream = TcpStream::connect(open_forward.address).await.unwrap();
            if ping(&mut stream).await.is_ok() {
                return stream;
            }
            tokio::task::yield_now().await;
        }
    };
    let stream = tokio::time::timeout(PATIENCE, again).await.unwrap();
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 2);
    // It did not live through a keepalive interval: the next drop is not chased.
    server.drop_sessions().await;
    ended(stream).await;
    ended(TcpStream::connect(open_forward.address).await.unwrap()).await;
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 2);
    // A new forward connects.
    let fresh = forward(&fx, &config, target).await;
    open(fresh.address).await;
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn an_unused_client_closes_after_ten_minutes() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let open_forward = forward(&fx, &config, target).await;
    let address = open_forward.address;
    drop(open_forward);
    closed(address).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(599)).await;
    tokio::time::resume();
    let kept = forward(&fx, &config, target).await;
    open(kept.address).await;
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 1, "still the same client");
    let address = kept.address;
    drop(kept);
    closed(address).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(601)).await;
    tokio::time::resume();
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    let fresh = forward(&fx, &config, target).await;
    open(fresh.address).await;
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_reader_that_takes_nothing_loses_its_connection_and_the_others_go_on() {
    let (fx, server, target) = (Fixture::new().await, Fake::start(Options::default()).await, echo().await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let healthy = forward(&fx, &config, target).await;
    let mut stream = open(healthy.address).await;
    let (flooded, mut dropped) = flood().await;
    let noisy = forward(&fx, &config, flooded).await;
    let mut unread = TcpStream::connect(noisy.address).await.unwrap();
    // The flood has arrived; from here nothing more of it is read.
    unread.read_exact(&mut [0; 1]).await.unwrap();
    // The host gives the connection up: the far end of it learns that.
    tokio::time::timeout(PATIENCE, dropped.recv()).await.unwrap().unwrap();
    for _ in 0..3 {
        ping(&mut stream).await.unwrap();
    }
    ended(unread).await;
}

#[tokio::test]
async fn a_configuration_has_at_most_64_forwards() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let config = trusted(&fx, &server, to("db", server.port)).await;
    let mut open_forwards = Vec::new();
    for _ in 0..64 {
        open_forwards.push(forward(&fx, &config, 1).await);
    }
    let refused = fx.ssh.forward(&config.id, "", "127.0.0.1", 1).await.map(drop).unwrap_err();
    assert_eq!(refused.code(), Code::SSHForwardLimit);
}

#[tokio::test]
async fn a_caller_that_leaves_stops_the_connection_it_asked_for() {
    let fx = Fixture::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = fx.save_with(to("silent", listener.local_addr().unwrap().port()), "p").await.unwrap();
    let mut stream = tokio::select! {
        _ = fx.ssh.forward(&config.id, "", "127.0.0.1", 80) => panic!("the server said nothing"),
        accepted = listener.accept() => accepted.unwrap().0,
    };
    let mut sink = tokio::io::sink();
    let drain = tokio::io::copy(&mut stream, &mut sink);
    // Well within the handshake's own deadline of 15 seconds.
    tokio::time::timeout(Duration::from_secs(10), drain).await.unwrap().unwrap();
}
