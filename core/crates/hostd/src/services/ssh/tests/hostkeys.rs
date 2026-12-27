//! What `known_hosts` and the server's list of algorithms make of a connection, and its warnings.

use russh::keys::agent::client::AgentClient;
use russh::keys::ssh_key::private::{KeypairData, RsaKeypair};
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, PrivateKey};
use tokio::net::UnixListener;

use super::super::client::{Hop, Step, WARNING_KNOWN_HOSTS_DIFFERS, WARNING_SHA1_USER_KEY};
use super::connect::{to, write};
use super::server::{ed25519, Fake, Options, PASSWORD as REMOTE_PASSWORD};
use super::*;

/// A public key of another type than the fake servers have.
const ECDSA: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBBvZup/13lA9hE8HopAa2j50MHK2lbbEA+SVd9F2AVFTc2V+3fsoKWTWFZ9ejarVzAE/CCti9m0gKKS6ZfgwVKE=";

#[tokio::test]
async fn a_server_without_the_key_types_on_file_has_changed_its_key() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    write(&fx, "known_hosts", &format!("[127.0.0.1]:{} {ECDSA}\n", server.port), 0o600);
    let config = fx.save_with(to("db", server.port), REMOTE_PASSWORD).await.unwrap();
    let refused = fx.test(&config).await;
    assert_eq!(refused.failure(), (Step::HostKey, Hop::Target, Code::SSHHostKeyChanged));
    assert_eq!(refused.failed.as_ref().unwrap().fingerprint, server.fingerprint());
    assert_eq!(refused.warnings, [""; 0]);
    // The owner's trust passes it, and says that `known_hosts` has another key.
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    let passed = fx.test(&config).await;
    assert!(passed.ok);
    assert_eq!(passed.warnings, [WARNING_KNOWN_HOSTS_DIFFERS]);
}

#[tokio::test]
async fn an_rsa_user_key_that_signs_with_sha1_is_warned_about() {
    let pair = RsaKeypair::random(&mut russh::keys::key::safe_rng(), 2048).unwrap();
    let key = PrivateKey::new(KeypairData::Rsa(pair), "").unwrap();
    let fx = Fixture::new().await;
    write(&fx, "id_rsa", &key.to_openssh(LineEnding::LF).unwrap(), 0o600);
    // A server that names no SHA-2 among the signatures it takes.
    for (algorithms, warnings) in
        [(Some(vec![Algorithm::Ed25519, Algorithm::Rsa { hash: None }]), vec![WARNING_SHA1_USER_KEY]), (None, vec![])]
    {
        let options = Options { keys: vec![ed25519(1)], algorithms, authorized: Some(key.public_key().clone()) };
        let server = Fake::start(options).await;
        let draft = Draft { auth: Some(Auth::KeyFile), key_path: "~/.ssh/id_rsa".to_owned(), ..to("rsa", server.port) };
        let config = fx.save(Draft { name: format!("rsa-{}", server.port), ..draft }).await.unwrap();
        fx.trust(&config, &server.fingerprint()).await.unwrap();
        let passed = fx.test(&config).await;
        assert!(passed.ok);
        assert_eq!(passed.warnings, warnings);
    }
    // The same when an agent signs.
    let socket = fx.dir.join("agent.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let accepted = futures::stream::unfold(listener, |listener| async move {
        let stream = listener.accept().await.map(|(stream, _)| stream);
        Some((stream, listener))
    });
    tokio::spawn(russh::keys::agent::server::serve(Box::pin(accepted), ()));
    AgentClient::connect_uds(&socket).await.unwrap().add_identity(&key, &[]).await.unwrap();
    let agent = Fixture::with_agent(socket).await;
    let algorithms = Some(vec![Algorithm::Ed25519, Algorithm::Rsa { hash: None }]);
    let server = Fake::start(Options { keys: vec![ed25519(1)], algorithms, authorized: Some(key.public_key().clone()) }).await;
    let config = agent.save(Draft { auth: Some(Auth::Agent), ..to("agent", server.port) }).await.unwrap();
    agent.trust(&config, &server.fingerprint()).await.unwrap();
    let passed = agent.test(&config).await;
    assert!(passed.ok);
    assert_eq!(passed.warnings, [WARNING_SHA1_USER_KEY]);
    // A key that is only offered, and refused, is not warned about.
    let algorithms = Some(vec![Algorithm::Ed25519, Algorithm::Rsa { hash: None }]);
    let server = Fake::start(Options { keys: vec![ed25519(1)], algorithms, authorized: None }).await;
    let draft = Draft { auth: Some(Auth::KeyFile), key_path: "~/.ssh/id_rsa".to_owned(), ..to("refused", server.port) };
    let config = fx.save(draft).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    let refused = fx.test(&config).await;
    assert_eq!(refused.failure(), (Step::Auth, Hop::Target, Code::SSHAuthFailed));
    assert_eq!(refused.warnings, [""; 0]);
}
