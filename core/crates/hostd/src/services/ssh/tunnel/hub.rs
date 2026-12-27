//! The task of one configuration. It alone owns the life of the client: connect, the one
//! reconnect after a drop, idle, close.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use futures::future::{join_all, BoxFuture};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::forward::{self, Listen};
use super::{Forward, Request};
use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::services::ssh::client::{Client, KEEPALIVE_INTERVAL};

/// How long a client with no forwards stays open (SSH-10).
const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// The most forwards open at once for one configuration.
const MAX_FORWARDS: usize = 64;
/// The most connections copying at once for one configuration.
pub(in crate::services::ssh) const MAX_CHANNELS: usize = if cfg!(test) { 16 } else { 256 };

/// Makes a new client for the configuration.
pub(in crate::services::ssh) type Connect = Box<dyn Fn() -> BoxFuture<'static, Result<Client, Error>> + Send + Sync>;

struct Hub {
    connect: Connect,
    logger: Arc<HostLogger>,
    connecting: Option<BoxFuture<'static, Result<Client, Error>>>,
    pending: Vec<Request>,
    client: watch::Sender<Option<Arc<Client>>>,
    connected_at: Instant,
    /// A reconnect was made and its client has not yet lived through a keepalive interval.
    reconnected: bool,
    forwards: JoinSet<()>,
    /// The parent of every forward's stop.
    all: CancellationToken,
    channels: Arc<Semaphore>,
    idle: Option<Instant>,
}

pub(super) async fn run(connect: Connect, logger: Arc<HostLogger>, mut requests: mpsc::Receiver<Request>, stop: CancellationToken) {
    let mut hub = Hub {
        connect,
        logger,
        connecting: None,
        pending: Vec::new(),
        client: watch::Sender::new(None),
        connected_at: Instant::now(),
        reconnected: false,
        forwards: JoinSet::new(),
        all: CancellationToken::new(),
        channels: Arc::new(Semaphore::new(MAX_CHANNELS)),
        idle: None,
    };
    let mut started = false;
    while !(started && hub.finished()) {
        let client = hub.client.borrow().clone();
        let ended = client.as_deref().map(Client::ended);
        let idle = hub.idle;
        // A connection nobody waits for and no forward needs is given up.
        let abandonable = hub.connecting.is_some() && !hub.pending.is_empty() && hub.forwards.is_empty();
        tokio::select! {
            () = stop.cancelled() => break,
            Some(request) = requests.recv() => {
                started = true;
                hub.acquire(request).await;
            }
            connected = async { hub.connecting.as_mut()?.await.into() }, if hub.connecting.is_some() => {
                if let Some(connected) = connected {
                    hub.connected(connected).await;
                }
            }
            () = async { if let Some(ended) = &ended { ended.cancelled().await } }, if ended.is_some() => hub.dead(),
            Some(_) = hub.forwards.join_next() => hub.arm_idle(),
            _ = join_all(hub.pending.iter_mut().map(|request| request.reply.closed())), if abandonable => {
                hub.pending.clear();
                hub.connecting = None;
            }
            () = async { if let Some(at) = idle { tokio::time::sleep_until(at).await } }, if idle.is_some() => break,
        }
    }
    hub.shutdown().await;
}

impl Hub {
    /// Nothing left to serve: no client, attempt, forward or waiting caller.
    fn finished(&self) -> bool {
        self.connecting.is_none() && self.client.borrow().is_none() && self.forwards.is_empty() && self.pending.is_empty()
    }

    async fn acquire(&mut self, request: Request) {
        self.reconnected = false;
        if self.forwards.len() + self.pending.len() >= MAX_FORWARDS {
            let message = "the configuration already has the maximum number of open forwards";
            let _ = request.reply.send(Err(Error::new(Code::SSHForwardLimit, message)));
            return;
        }
        if self.client.borrow().is_some() {
            self.complete(request).await;
            return;
        }
        self.pending.push(request);
        if self.connecting.is_none() {
            self.connecting = Some((self.connect)());
        }
    }

    /// Opens the listener of a request.
    async fn complete(&mut self, request: Request) {
        if request.reply.is_closed() {
            return;
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let bound = listener.and_then(|listener| Ok((listener.local_addr()?, listener)));
        let Ok((address, listener)) = bound else {
            let _ = request.reply.send(Err(Error::new(Code::Unavailable, "listen on loopback")));
            return;
        };
        let stop = self.all.child_token();
        let listen = Listen {
            listener,
            host: request.host.into(),
            port: request.port,
            current: self.client.subscribe(),
            channels: Arc::clone(&self.channels),
            stop: stop.clone(),
        };
        self.forwards.spawn(forward::run(listen));
        self.idle = None;
        // A caller that left drops the forward, which stops the listener.
        let _ = request.reply.send(Ok(Forward { address, _release: stop.drop_guard() }));
    }

    async fn connected(&mut self, connected: Result<Client, Error>) {
        self.connecting = None;
        let pending = std::mem::take(&mut self.pending);
        match connected {
            Ok(client) => {
                self.client.send_replace(Some(Arc::new(client)));
                self.connected_at = Instant::now();
                for request in pending {
                    self.complete(request).await;
                }
                self.arm_idle();
            }
            Err(error) => {
                self.logger.log(LogLevel::Warn, &format!("ssh connect failed: {}", error.code()));
                for request in pending {
                    let _ = request.reply.send(Err(Error::new(error.code(), error.message())));
                }
            }
        }
    }

    /// The client ended on its own. The forwards keep their listeners and lose their connections;
    /// one reconnect lets new ones through.
    fn dead(&mut self) {
        if self.connected_at.elapsed() >= KEEPALIVE_INTERVAL {
            self.reconnected = false;
        }
        self.client.send_replace(None);
        self.idle = None;
        if self.forwards.is_empty() {
            return;
        }
        if self.reconnected {
            self.logger.log(LogLevel::Warn, "ssh client dropped again; not reconnecting until a new forward");
            return;
        }
        self.reconnected = true;
        self.logger.log(LogLevel::Warn, "ssh client dropped; reconnecting once");
        self.connecting = Some((self.connect)());
    }

    fn arm_idle(&mut self) {
        if self.client.borrow().is_some() && self.forwards.is_empty() && self.idle.is_none() {
            self.idle = Some(Instant::now() + IDLE_TIMEOUT);
        }
    }

    async fn shutdown(mut self) {
        // The client closes first: that ends every open that is waiting on it.
        if let Some(client) = self.client.send_replace(None) {
            client.close();
        }
        self.all.cancel();
        while self.forwards.join_next().await.is_some() {}
    }
}
