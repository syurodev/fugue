//! What bounds a connection attempt, and the checks on the way to the trust commit.

use std::sync::atomic::Ordering;

use russh::keys::agent::client::AgentClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixListener};

use super::super::client::{Hop, Step};
use super::connect::to;
use super::server::{ed25519, Fake, Options};
use super::*;

/// A listener that nothing answers on, and a configuration that reaches it.
async fn silent(fx: &Fixture) -> (TcpListener, Config) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = fx.save_with(to("silent", listener.local_addr().unwrap().port()), "p").await.unwrap();
    (listener, config)
}

#[tokio::test]
async fn only_so_many_tests_run_at_once() {
    let fx = Fixture::new().await;
    let (_listener, config) = silent(&fx).await;
    let test = || fx.ssh.test(config.id.clone(), String::new());
    let mut running = Vec::new();
    for _ in 0..super::super::running::MAX_TESTS {
        running.push(test().await.unwrap());
    }
    refused(test().await.map(drop), Code::Unavailable, "too many ssh tests are running; wait for one to end");
    // A caller that leaves gives its place back.
    running.pop();
    let again = async {
        loop {
            match test().await {
                Ok(tested) => break tested,
                Err(_) => tokio::task::yield_now().await,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), again).await.unwrap();
}

/// The key exchange names and the host key algorithms of the client's first key exchange message.
async fn offered(stream: &mut TcpStream) -> (String, String) {
    let mut byte = [0];
    while byte[0] != b'\n' {
        stream.read_exact(&mut byte).await.unwrap();
    }
    let length = stream.read_u32().await.unwrap();
    assert!(length < 64 * 1024);
    let mut packet = vec![0; length as usize];
    stream.read_exact(&mut packet).await.unwrap();
    // The padding length, the message number and the cookie, then the lists.
    assert_eq!(packet[1], 20, "not a key exchange message");
    let mut lists = &packet[18..];
    let mut list = || {
        let (size, rest) = lists.split_at(4);
        let (value, rest) = rest.split_at(u32::from_be_bytes(size.try_into().unwrap()) as usize);
        lists = rest;
        String::from_utf8(value.to_vec()).unwrap()
    };
    (list(), list())
}

#[tokio::test]
async fn strict_key_exchange_is_asked_for_and_no_host_certificate_or_sha1() {
    let fx = Fixture::new().await;
    let (listener, config) = silent(&fx).await;
    let _tested = fx.ssh.test(config.id.clone(), String::new()).await.unwrap();
    let (mut stream, _) = listener.accept().await.unwrap();
    stream.write_all(b"SSH-2.0-silent\r\n").await.unwrap();
    let (exchange, host_keys) = tokio::time::timeout(Duration::from_secs(10), offered(&mut stream)).await.unwrap();
    for name in ["ext-info-c", "kex-strict-c-v00@openssh.com"] {
        assert!(exchange.split(',').any(|offered| offered == name), "{name} is not in {exchange}");
    }
    let plain = "rsa-sha2-256,rsa-sha2-512,ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521,ssh-ed25519";
    assert_eq!(host_keys, plain);
}

#[tokio::test]
async fn at_most_64_identities_of_an_agent_are_offered() {
    let (dir, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let socket = dir.dir.join("agent.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let accepted = futures::stream::unfold(listener, |listener| async move {
        let stream = listener.accept().await.map(|(stream, _)| stream);
        Some((stream, listener))
    });
    tokio::spawn(russh::keys::agent::server::serve(Box::pin(accepted), ()));
    let mut agent = AgentClient::connect_uds(&socket).await.unwrap();
    for seed in 100..165 {
        agent.add_identity(&ed25519(seed), &[]).await.unwrap();
    }
    let fx = Fixture::with_agent(socket).await;
    let config = fx.save(Draft { auth: Some(Auth::Agent), ..to("agent", server.port) }).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHAuthFailed));
    assert_eq!(server.seen.keys_tried.load(Ordering::SeqCst), 64);
}

#[tokio::test]
async fn a_lock_since_a_trust_began_refuses_its_commit() {
    let fx = Fixture::new().await;
    let saved = fx.save(draft("db")).await.unwrap();
    // The trust is begun, and waits for this while the vault is locked and unlocked again.
    let hold = fx.ssh.writes.lock().await;
    let fingerprint = format!("SHA256:{}", "a".repeat(43));
    let mut trusting = Box::pin(fx.ssh.trust_host_key(saved.id.clone(), String::new(), fingerprint));
    assert!((&mut trusting).now_or_never().is_none());
    fx.vault.lock();
    fx.unlock().await;
    drop(hold);
    refused(trusting.await, Code::FailedPrecondition, "vault is locked");
    assert!(fx.ssh.get(saved.id.clone(), String::new()).await.unwrap().trusted_host_keys.is_empty());
}
