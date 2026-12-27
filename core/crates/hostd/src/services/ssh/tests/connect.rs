//! `Test` and `TrustHostKey` against the server of the test: host keys, the three ways to
//! authenticate, a jump, and the failures of each step.

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::Ordering;
use std::time::Duration;

use russh::keys::ssh_key::LineEnding;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixListener;

use super::super::check::{Progress, Tested};
use super::super::client::{Hop, Status, Step, StepEvent, WARNING_KEY_FILE_MODE, WARNING_SHA1_HOST_KEY};
use super::server::{ed25519, Fake, Options, PASSWORD as REMOTE_PASSWORD, USER};
use super::*;

/// What a test of a configuration gave.
pub(super) struct Outcome {
    pub(super) events: Vec<StepEvent>,
    pub(super) ok: bool,
    pub(super) failed: Option<StepEvent>,
    pub(super) warnings: Vec<&'static str>,
}

impl Outcome {
    /// The step, hop and code of the failure.
    pub(super) fn failure(&self) -> (Step, Hop, Code) {
        assert!(!self.ok, "the test passed");
        let failed = self.failed.as_ref().unwrap();
        (failed.step, failed.hop, failed.code.unwrap())
    }
}

/// Reads a running test to its result.
pub(super) async fn outcome(mut tested: Tested) -> Outcome {
    let mut events = Vec::new();
    while let Some(message) = tested.recv().await {
        match message.unwrap() {
            Progress::Step(event) => events.push(event),
            Progress::Done { ok, failed, warnings } => return Outcome { events, ok, failed, warnings },
        }
    }
    panic!("the test ended without a result");
}

impl Fixture {
    pub(super) async fn test(&self, config: &Config) -> Outcome {
        outcome(self.ssh.test(config.id.clone(), config.scope.workspace_id.clone()).await.unwrap()).await
    }

    pub(super) async fn trust(&self, config: &Config, fingerprint: &str) -> Result<Config, Error> {
        self.ssh.trust_host_key(config.id.clone(), config.scope.workspace_id.clone(), fingerprint.to_owned()).await
    }
}

/// A password configuration for the server on `port`.
pub(super) fn to(name: &str, port: u16) -> Draft {
    Draft { host: "127.0.0.1".to_owned(), port: u32::from(port), user: USER.to_owned(), ..draft(name) }
}

fn keyed(name: &str, port: u16, path: &str, save_mode: SaveMode) -> Draft {
    Draft { auth: Some(Auth::KeyFile), key_path: path.to_owned(), save_mode: Some(save_mode), ..to(name, port) }
}

pub(super) fn write(fx: &Fixture, name: &str, data: &str, mode: u32) {
    let ssh = fx.dir.join("home/.ssh");
    fs::create_dir_all(&ssh).unwrap();
    fs::write(ssh.join(name), data).unwrap();
    fs::set_permissions(ssh.join(name), fs::Permissions::from_mode(mode)).unwrap();
}

#[tokio::test]
async fn the_owner_trusts_a_host_key_before_anything_is_sent() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let config = fx.save_with(to("db", server.port), REMOTE_PASSWORD).await.unwrap();
    let first = fx.test(&config).await;
    assert_eq!(first.failure(), (Step::HostKey, Hop::Target, Code::SSHHostKeyUnknown));
    assert_eq!(first.failed.unwrap().fingerprint, server.fingerprint());
    assert!(server.seen.sessions.lock().unwrap().is_empty(), "the password went to a server nobody trusted");

    refused(fx.trust(&config, "SHA256:short").await, Code::SSHInvalidConfig, "fingerprint must be a SHA256 host key fingerprint");
    let other = super::super::client::fingerprint(ed25519(9).public_key());
    fx.trust(&config, &other).await.unwrap();
    let changed = fx.test(&config).await;
    assert_eq!(changed.failure(), (Step::HostKey, Hop::Target, Code::SSHHostKeyChanged));
    assert_eq!(changed.failed.unwrap().known, [other]);
    assert!(server.seen.sessions.lock().unwrap().is_empty());

    let trusted = fx.trust(&config, &server.fingerprint()).await.unwrap();
    assert_eq!((trusted.trusted_host_keys.len(), trusted.has_secret), (2, true));
    let passed = fx.test(&config).await;
    assert!(passed.ok && passed.failed.is_none() && passed.warnings.is_empty());
    let steps: Vec<_> = passed.events.iter().map(|e| (e.step, e.status)).collect();
    let order = [Step::Dns, Step::Tcp, Step::Handshake, Step::HostKey, Step::Auth, Step::Channel];
    let expected: Vec<_> = order.into_iter().flat_map(|step| [(step, Status::Running), (step, Status::Ok)]).collect();
    assert_eq!(steps, expected);
    assert!(server.seen.asked.lock().unwrap().is_empty(), "a test forwards nothing");

    fx.vault.lock();
    assert_eq!(fx.trust(&config, &server.fingerprint()).await.unwrap_err().code(), Code::FailedPrecondition);
    assert_eq!(fx.ssh.test(config.id.clone(), String::new()).await.unwrap_err().code(), Code::FailedPrecondition);
}

#[tokio::test]
async fn known_hosts_decides_before_what_was_trusted() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let config = fx.save_with(to("db", server.port), REMOTE_PASSWORD).await.unwrap();
    write(&fx, "known_hosts", &format!("# mine\n{}", server.known_line()), 0o600);
    assert!(fx.test(&config).await.ok);

    let name = format!("[127.0.0.1]:{}", server.port);
    let salt = [7; 20];
    let mut mac = <hmac::Hmac<sha1::Sha1> as hmac::KeyInit>::new_from_slice(&salt).unwrap();
    hmac::Mac::update(&mut mac, name.as_bytes());
    let encode = |bytes: &[u8]| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
    let key = server.known_line();
    let key = key.split_once(' ').unwrap().1;
    let hashed = format!("|1|{}|{} {key}", encode(&salt), encode(&hmac::Mac::finalize(mac).into_bytes()));
    write(&fx, "known_hosts", &hashed, 0o600);
    assert!(fx.test(&config).await.ok, "a hashed name");

    let other = ed25519(9).public_key().to_openssh().unwrap();
    write(&fx, "known_hosts", &format!("{name} {other}\n"), 0o600);
    let changed = fx.test(&config).await;
    assert_eq!(changed.failure(), (Step::HostKey, Hop::Target, Code::SSHHostKeyChanged));
    assert_eq!(changed.failed.unwrap().known, [super::super::client::fingerprint(ed25519(9).public_key())]);

    let revoked = format!("@revoked * {}{}", key, server.known_line());
    write(&fx, "known_hosts", &revoked, 0o600);
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    assert_eq!(fx.test(&config).await.failure(), (Step::HostKey, Hop::Target, Code::SSHHostKeyRevoked));

    // A file over the limit, though every line of it would do.
    let long = format!("{}{}", server.known_line(), "# filler\n".repeat(500_000));
    write(&fx, "known_hosts", &long, 0o600);
    assert_eq!(fx.test(&config).await.failure(), (Step::HostKey, Hop::Target, Code::SSHConnectFailed));
    write(&fx, "known_hosts", &format!("{}not a line\n", server.known_line()), 0o600);
    assert_eq!(fx.test(&config).await.failure(), (Step::HostKey, Hop::Target, Code::SSHConnectFailed));
    fs::remove_file(fx.dir.join("home/.ssh/known_hosts")).unwrap();
    fs::create_dir(fx.dir.join("home/.ssh/known_hosts")).unwrap();
    assert_eq!(fx.test(&config).await.failure(), (Step::HostKey, Hop::Target, Code::SSHConnectFailed));
    assert_eq!(server.seen.sessions.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_password_comes_from_where_its_save_mode_keeps_it() {
    let (fx, server) = (Fixture::new().await, Fake::start(Options::default()).await);
    let never = Draft { save_mode: Some(SaveMode::Never), ..to("asked", server.port) };
    let asked = fx.trust(&fx.save(never).await.unwrap(), &server.fingerprint()).await.unwrap();
    assert_eq!(fx.test(&asked).await.failure(), (Step::Auth, Hop::Target, Code::SSHPasswordRequired));
    assert_eq!(server.seen.connections.load(Ordering::SeqCst), 0, "asked before anything was dialled");
    let provide = |secret: &str| fx.ssh.provide_secret(asked.id.clone(), String::new(), Secret::new(secret.into()));
    provide("wrong-password").await.unwrap();
    assert_eq!(fx.test(&asked).await.failure(), (Step::Auth, Hop::Target, Code::SSHAuthFailed));
    provide(REMOTE_PASSWORD).await.unwrap();
    assert!(fx.test(&asked).await.ok);
    // One attempt got it.
    assert_eq!(fx.test(&asked).await.failure(), (Step::Auth, Hop::Target, Code::SSHPasswordRequired));

    let kept = fx.save_with(Draft { save_mode: Some(SaveMode::UntilRestart), ..to("kept", server.port) }, REMOTE_PASSWORD).await;
    let kept = fx.trust(&kept.unwrap(), &server.fingerprint()).await.unwrap();
    assert!(fx.test(&kept).await.ok && fx.test(&kept).await.ok);
}

#[tokio::test]
async fn a_key_file_is_read_at_each_attempt() {
    let client_key = ed25519(7);
    let options = Options { authorized: Some(client_key.public_key().clone()), ..Options::default() };
    let (fx, server) = (Fixture::new().await, Fake::start(options).await);
    let plain = client_key.to_openssh(LineEnding::LF).unwrap();
    write(&fx, "id", &plain, 0o600);
    let config = fx.save(keyed("key", server.port, "~/.ssh/id", SaveMode::Never)).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    let passed = fx.test(&config).await;
    assert!(passed.ok && passed.warnings.is_empty());

    write(&fx, "id", &plain, 0o644);
    let wide = fx.test(&config).await;
    assert!(wide.ok);
    assert_eq!(wide.warnings, [WARNING_KEY_FILE_MODE]);

    let sealed = client_key.encrypt(&mut russh::keys::key::safe_rng(), "phrase").unwrap();
    write(&fx, "id", &sealed.to_openssh(LineEnding::LF).unwrap(), 0o600);
    assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHKeyUnlockRequired));
    let provide = |secret: &str| fx.ssh.provide_secret(config.id.clone(), String::new(), Secret::new(secret.into()));
    provide("not-the-phrase").await.unwrap();
    assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHAuthFailed));
    provide("phrase").await.unwrap();
    assert!(fx.test(&config).await.ok);

    for unusable in ["PuTTY-User-Key-File-2: ssh-ed25519\n", "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n", "nothing"] {
        write(&fx, "id", unusable, 0o600);
        assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHKeyFileInvalid), "{unusable}");
    }
    // A usable key in a file over the limit.
    write(&fx, "id", &format!("{}{}", *plain, "\n".repeat(64 * 1024)), 0o600);
    assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHKeyFileInvalid));
    fs::remove_file(fx.dir.join("home/.ssh/id")).unwrap();
    assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHKeyFileNotFound));
    // A FIFO with no writer must not hold the host.
    #[allow(clippy::disallowed_methods)]
    let made = std::process::Command::new("mkfifo").arg(fx.dir.join("home/.ssh/id")).status().unwrap();
    assert!(made.success());
    assert_eq!(fx.test(&config).await.failure(), (Step::Auth, Hop::Target, Code::SSHKeyFileInvalid));
}

#[tokio::test]
async fn the_agent_signs_and_no_key_leaves_it() {
    let client_key = ed25519(7);
    let options = Options { authorized: Some(client_key.public_key().clone()), ..Options::default() };
    let (dir, server) = (Fixture::new().await, Fake::start(options).await);
    let socket = dir.dir.join("agent.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let accepted = futures::stream::unfold(listener, |listener| async move {
        let stream = listener.accept().await.map(|(stream, _)| stream);
        Some((stream, listener))
    });
    tokio::spawn(russh::keys::agent::server::serve(Box::pin(accepted), ()));
    let mut agent = russh::keys::agent::client::AgentClient::connect_uds(&socket).await.unwrap();
    agent.add_identity(&client_key, &[]).await.unwrap();

    let fx = Fixture::with_agent(socket).await;
    let config = fx.save(Draft { auth: Some(Auth::Agent), ..to("agent", server.port) }).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    assert!(fx.test(&config).await.ok);
    let none = dir.save(Draft { auth: Some(Auth::Agent), ..to("agent", server.port) }).await.unwrap();
    assert_eq!(dir.test(&none).await.failure(), (Step::Auth, Hop::Target, Code::SSHAuthFailed));
}

#[tokio::test]
async fn a_jump_is_its_own_hop_with_its_own_host_key() {
    let fx = Fixture::new().await;
    let bastion = Fake::start(Options::default()).await;
    let target = Fake::start(Options { keys: vec![ed25519(2)], ..Options::default() }).await;
    let jump = fx.save_with(to("bastion", bastion.port), REMOTE_PASSWORD).await.unwrap();
    let draft = Draft { proxy_jump_id: jump.id.clone(), ..to("target", target.port) };
    let config = fx.save_with(draft, REMOTE_PASSWORD).await.unwrap();
    assert_eq!(fx.test(&config).await.failure(), (Step::HostKey, Hop::Jump, Code::SSHHostKeyUnknown));
    fx.trust(&jump, &bastion.fingerprint()).await.unwrap();
    let second = fx.test(&config).await;
    assert_eq!(second.failure(), (Step::HostKey, Hop::Target, Code::SSHHostKeyUnknown));
    assert!(second.events.iter().any(|e| (e.step, e.hop, e.status) == (Step::Jump, Hop::Target, Status::Ok)));
    fx.trust(&config, &target.fingerprint()).await.unwrap();
    assert!(fx.test(&config).await.ok);
    let asked = bastion.seen.asked.lock().unwrap().clone();
    assert_eq!(asked.last(), Some(&("127.0.0.1".to_owned(), u32::from(target.port))));
}

#[tokio::test]
async fn a_jump_of_a_jump_is_not_followed() {
    let fx = Fixture::new().await;
    let far = fx.save_with(to("far", 1), "p").await.unwrap();
    let jump = fx.save_with(to("jump", 1), "p").await.unwrap();
    let config = fx.save_with(Draft { proxy_jump_id: jump.id.clone(), ..to("db", 1) }, "p").await.unwrap();
    // No save gives a jump its own jump: the row is written as another writer could.
    let (vault, id, through) = (fx.vault.clone(), jump.id.clone(), far.id.clone());
    fx.store
        .call(move |conn| {
            let (mut jump, body) = super::super::store::load(conn, &id)?.open(&vault)?;
            jump.proxy_jump_id = through;
            super::super::store::update(conn, &vault, &jump, &body)
        })
        .await
        .unwrap();
    let mut tested = fx.ssh.test(config.id.clone(), String::new()).await.unwrap();
    let nested = "the jump configuration has its own jump; only one level is allowed";
    refused(tested.recv().await.unwrap(), Code::SSHInvalidConfig, nested);
}

#[tokio::test]
async fn a_configuration_trusts_at_most_64_keys() {
    let fx = Fixture::new().await;
    let config = fx.save_with(to("db", 1), "p").await.unwrap();
    for n in 0..64 {
        fx.trust(&config, &format!("SHA256:{n:043}")).await.unwrap();
    }
    let full = "the configuration already trusts the maximum number of host keys";
    refused(fx.trust(&config, &format!("SHA256:{:043}", 64)).await, Code::SSHInvalidConfig, full);
    assert_eq!(fx.trust(&config, &format!("SHA256:{:043}", 0)).await.unwrap().trusted_host_keys.len(), 64);
}

#[tokio::test]
async fn each_step_says_how_it_failed() {
    let fx = Fixture::new().await;
    let trusted = |name: &'static str, port: u16, fingerprint: String| {
        let fx = &fx;
        async move {
            let config = fx.save_with(to(name, port), REMOTE_PASSWORD).await.unwrap();
            fx.trust(&config, &fingerprint).await.unwrap()
        }
    };
    let unresolved = fx.save_with(Draft { host: "no-such-host.invalid".to_owned(), ..draft("dns") }, "p").await.unwrap();
    assert_eq!(fx.test(&unresolved).await.failure(), (Step::Dns, Hop::Target, Code::SSHConnectFailed));
    // A port that was free a moment ago.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let unreachable = fx.save_with(to("tcp", closed), "p").await.unwrap();
    assert_eq!(fx.test(&unreachable).await.failure(), (Step::Tcp, Hop::Target, Code::SSHConnectFailed));
    let server = Fake::start(Options::default()).await;
    server.seen.no_sessions.store(true, Ordering::SeqCst);
    let config = trusted("channel", server.port, server.fingerprint()).await;
    assert_eq!(fx.test(&config).await.failure(), (Step::Channel, Hop::Target, Code::SSHConnectFailed));
}

#[tokio::test]
async fn a_server_that_says_nothing_is_given_up() {
    let fx = Fixture::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = fx.save_with(to("silent", port), "p").await.unwrap();
    let mut tested = fx.ssh.test(config.id.clone(), String::new()).await.unwrap();
    let (mut stream, _) = listener.accept().await.unwrap();
    let handshaking = |e: &StepEvent| (e.step, e.status) == (Step::Handshake, Status::Running);
    while !matches!(tested.recv().await, Some(Ok(Progress::Step(e))) if handshaking(&e)) {}
    tokio::time::pause();
    let failed = loop {
        match tested.recv().await.unwrap().unwrap() {
            Progress::Step(_) => {}
            Progress::Done { failed, .. } => break failed.unwrap(),
        }
    };
    assert_eq!((failed.step, failed.code), (Step::Handshake, Some(Code::DeadlineExceeded)));
    // The connection ends with the attempt: the server reads to the end of the stream.
    tokio::io::copy(&mut stream, &mut tokio::io::sink()).await.unwrap();
}

#[tokio::test]
async fn a_lock_ends_a_test_that_is_running() {
    let fx = Fixture::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = fx.save_with(to("silent", listener.local_addr().unwrap().port()), "p").await.unwrap();
    let mut tested = fx.ssh.test(config.id.clone(), String::new()).await.unwrap();
    let (mut stream, _) = listener.accept().await.unwrap();
    let handshaking = |e: &StepEvent| (e.step, e.status) == (Step::Handshake, Status::Running);
    while !matches!(tested.recv().await, Some(Ok(Progress::Step(e))) if handshaking(&e)) {}
    fx.vault.lock();
    let failed = loop {
        match tested.recv().await.unwrap().unwrap() {
            Progress::Step(_) => {}
            Progress::Done { ok, failed, .. } => break (ok, failed.unwrap()),
        }
    };
    assert_eq!((failed.0, failed.1.step, failed.1.code), (false, Step::Handshake, Some(Code::Canceled)));
    tokio::io::copy(&mut stream, &mut tokio::io::sink()).await.unwrap();
}

#[tokio::test]
async fn a_caller_that_leaves_ends_its_test() {
    let fx = Fixture::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = fx.save_with(to("silent", listener.local_addr().unwrap().port()), "p").await.unwrap();
    let tested = fx.ssh.test(config.id.clone(), String::new()).await.unwrap();
    let (mut stream, _) = listener.accept().await.unwrap();
    // A banner and then nothing: the library has moved the connection to a task of its own once it
    // sends its key exchange, which the caller's going does not reach.
    stream.write_all(b"SSH-2.0-silent\r\n").await.unwrap();
    let mut read = Vec::new();
    while !read.windows(2).position(|pair| pair == b"\r\n").is_some_and(|end| read.len() > end + 2) {
        let mut chunk = [0; 512];
        let got = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk)).await.unwrap().unwrap();
        assert!(got > 0, "the client closed during the banner");
        read.extend_from_slice(&chunk[..got]);
    }
    drop(tested);
    let mut sink = tokio::io::sink();
    let drain = tokio::io::copy(&mut stream, &mut sink);
    // Well within the handshake's own deadline of 15 seconds.
    tokio::time::timeout(Duration::from_secs(10), drain).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_configuration_of_another_workspace_is_neither_tested_nor_trusted() {
    let fx = Fixture::new().await;
    let config = fx.save_with(Draft { port: 1, ..in_workspace("w", WORKSPACE) }, "p").await.unwrap();
    let other = "other".to_owned();
    let tested = fx.ssh.test(config.id.clone(), other.clone()).await.map(drop);
    assert_eq!(tested.unwrap_err().code(), Code::SSHNotFound);
    let trusted = fx.ssh.trust_host_key(config.id.clone(), other, format!("SHA256:{}", "a".repeat(43))).await;
    assert_eq!(trusted.unwrap_err().code(), Code::SSHNotFound);
}

#[tokio::test]
async fn a_server_with_only_sha1_host_keys_passes_with_a_warning() {
    use russh::keys::ssh_key::private::{KeypairData, RsaKeypair};
    let pair = RsaKeypair::random(&mut russh::keys::key::safe_rng(), 2048).unwrap();
    let key = russh::keys::PrivateKey::new(KeypairData::Rsa(pair), "").unwrap();
    let algorithms = vec![russh::keys::Algorithm::Rsa { hash: None }];
    let server = Fake::start(Options { keys: vec![key], algorithms: Some(algorithms), ..Options::default() }).await;
    let fx = Fixture::new().await;
    let config = fx.save_with(to("old", server.port), REMOTE_PASSWORD).await.unwrap();
    fx.trust(&config, &server.fingerprint()).await.unwrap();
    let passed = fx.test(&config).await;
    assert!(passed.ok);
    assert_eq!(passed.warnings, [WARNING_SHA1_HOST_KEY]);
}
