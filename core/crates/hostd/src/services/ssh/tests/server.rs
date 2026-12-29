//! An SSH server inside the test, on a loopback port: the library's server with host keys made
//! from fixed seeds, so that no key is stored in the source.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelOpenFailure, Disconnect, Preferred};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::super::client::fingerprint;

pub(super) const USER: &str = "deploy";
pub(super) const PASSWORD: &str = "remote-password";

pub(in crate::services) fn ed25519(seed: u8) -> PrivateKey {
    let pair = Ed25519Keypair::from_seed(&[seed; 32]);
    PrivateKey::new(KeypairData::Ed25519(pair), "").unwrap()
}

#[derive(Default)]
pub(super) struct Seen {
    /// The connections the server took.
    pub(super) connections: AtomicU64,
    /// Where `direct-tcpip` channels were asked to go.
    pub(super) asked: Mutex<Vec<(String, u32)>>,
    /// The handles of the authenticated sessions.
    pub(super) sessions: Mutex<Vec<server::Handle>>,
    /// Refuse every `session` channel.
    pub(super) no_sessions: AtomicBool,
    /// The passwords a user tried to authenticate with.
    pub(super) passwords: Mutex<Vec<String>>,
    /// The public keys a user tried to authenticate with.
    pub(super) keys_tried: AtomicU64,
}

struct Connection {
    seen: Arc<Seen>,
    authorized: Option<PublicKey>,
}

impl server::Handler for Connection {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.seen.passwords.lock().unwrap().push(password.to_owned());
        Ok(if user == USER && password == PASSWORD { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        self.seen.keys_tried.fetch_add(1, Ordering::SeqCst);
        let known = self.authorized.as_ref().is_some_and(|k| k.key_data() == key.public_key.key_data());
        Ok(if user == USER && known { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_succeeded(&mut self, session: &mut Session) -> Result<(), Self::Error> {
        self.seen.sessions.lock().unwrap().push(session.handle());
        Ok(())
    }

    async fn channel_open_session(
        &mut self,
        _: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.seen.no_sessions.load(Ordering::SeqCst) {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        } else {
            reply.accept().await;
        }
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.seen.asked.lock().unwrap().push((host.to_owned(), port));
        match TcpStream::connect((host, u16::try_from(port).unwrap())).await {
            Ok(target) => {
                reply.accept().await;
                // Either side that ends closes both.
                tokio::spawn(async move {
                    let (mut from_client, mut to_client) = tokio::io::split(channel.into_stream());
                    let (mut from_target, mut to_target) = target.into_split();
                    tokio::select! {
                        _ = tokio::io::copy(&mut from_client, &mut to_target) => {}
                        _ = tokio::io::copy(&mut from_target, &mut to_client) => {}
                    }
                });
            }
            Err(_) => reply.reject(ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// What a fake server is made of.
pub(in crate::services) struct Options {
    pub(in crate::services) keys: Vec<PrivateKey>,
    /// The host key algorithms it has, when not the library's default.
    pub(in crate::services) algorithms: Option<Vec<Algorithm>>,
    pub(in crate::services) authorized: Option<PublicKey>,
}

impl Default for Options {
    fn default() -> Self {
        Self { keys: vec![ed25519(1)], algorithms: None, authorized: None }
    }
}

pub(in crate::services) struct Fake {
    pub(in crate::services) port: u16,
    pub(super) seen: Arc<Seen>,
    keys: Vec<PrivateKey>,
    accepting: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Fake {
    pub(in crate::services) async fn start(options: Options) -> Self {
        let Options { keys, algorithms, authorized } = options;
        let mut preferred = Preferred::default();
        if let Some(algorithms) = algorithms {
            preferred.key = algorithms.into();
        }
        let config = Arc::new(server::Config {
            keys: keys.clone(),
            preferred,
            auth_rejection_time: std::time::Duration::ZERO,
            auth_rejection_time_initial: Some(std::time::Duration::ZERO),
            inactivity_timeout: None,
            // No bound of its own, so that the client's shows.
            max_auth_attempts: 0,
            ..server::Config::default()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Seen::default());
        let noted = Arc::clone(&seen);
        let accepting = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                noted.connections.fetch_add(1, Ordering::SeqCst);
                let connection = Connection { seen: Arc::clone(&noted), authorized: authorized.clone() };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, stream, connection).await {
                        let _ = session.await;
                    }
                });
            }
        });
        Self { port, seen, keys, accepting }
    }

    /// The fingerprint of the first host key.
    pub(in crate::services) fn fingerprint(&self) -> String {
        fingerprint(self.keys[0].public_key())
    }

    /// The first host key as a line of `known_hosts` for this server.
    pub(super) fn known_line(&self) -> String {
        let key = self.keys[0].public_key().to_openssh().unwrap();
        format!("[127.0.0.1]:{} {key}\n", self.port)
    }

    /// Ends every session from the server's side.
    pub(super) async fn drop_sessions(&self) {
        let sessions = std::mem::take(&mut *self.seen.sessions.lock().unwrap());
        for session in sessions {
            let _ = session.disconnect(Disconnect::ByApplication, String::new(), String::new()).await;
        }
    }
}

/// A port that sends without end to whoever connects, and says when a connection stopped taking it.
pub(super) async fn flood() -> (u16, mpsc::Receiver<()>) {
    let (dropped, stopped) = mpsc::channel(1);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let dropped = dropped.clone();
            tokio::spawn(async move {
                let data = vec![b'x'; 64 * 1024];
                while tokio::io::AsyncWriteExt::write_all(&mut stream, &data).await.is_ok() {}
                let _ = dropped.try_send(());
            });
        }
    });
    (port, stopped)
}

/// A port that sends back what it receives.
pub(super) async fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    port
}

/// What a [`Relay`] does with the bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Flow {
    /// Connections are taken and nothing passes yet.
    Held,
    Passing,
    /// What the client sends is not read any more.
    Unread,
    /// What either side sends is read and dropped.
    Lost,
}

/// A port in front of a server, between whose two sides a test decides what passes.
pub(super) struct Relay {
    pub(super) port: u16,
    pub(super) flow: watch::Sender<Flow>,
    /// The connections it took.
    pub(super) taken: watch::Receiver<u32>,
}

/// Copies while the flow lets it.
async fn pass(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, mut flow: watch::Receiver<Flow>, unread: bool) {
    let mut buffer = [0; 16 * 1024];
    loop {
        if flow.wait_for(|flow| *flow != Flow::Held && !(unread && *flow == Flow::Unread)).await.is_err() {
            return;
        }
        let Ok(read @ 1..) = from.read(&mut buffer).await else { return };
        if *flow.borrow() != Flow::Lost && to.write_all(&buffer[..read]).await.is_err() {
            return;
        }
    }
}

pub(super) async fn relay(target: u16, first: Flow) -> Relay {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (flow, watched) = watch::channel(first);
    let (count, taken) = watch::channel(0);
    tokio::spawn(async move {
        while let Ok((near, _)) = listener.accept().await {
            count.send_modify(|n| *n += 1);
            let mut flow = watched.clone();
            tokio::spawn(async move {
                if flow.wait_for(|flow| *flow != Flow::Held).await.is_err() {
                    return;
                }
                let Ok(far) = TcpStream::connect(("127.0.0.1", target)).await else { return };
                let ((from_client, to_client), (from_server, to_server)) = (near.into_split(), far.into_split());
                tokio::join!(pass(from_client, to_server, flow.clone(), true), pass(from_server, to_client, flow, false));
            });
        }
    });
    Relay { port, flow, taken }
}

impl Relay {
    /// Waits until a connection was taken.
    pub(super) async fn reached(&mut self) {
        self.taken.wait_for(|taken| *taken > 0).await.unwrap();
    }
}
