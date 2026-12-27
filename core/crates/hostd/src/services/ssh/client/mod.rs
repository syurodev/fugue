//! The SSH client: connect, check the host key, authenticate, jump, keep alive, end. It knows no
//! configuration, row or vault: the caller gives a server and its credential. The test and the
//! tunnel are its users. It opens `session` channels without a request and `direct-tcpip`
//! channels, nothing else: no exec, no pty, no agent forwarding, no SFTP (SSH-07).

mod auth;
mod config;
mod dial;
mod file;
mod guard;
mod handler;
mod hostkey;
mod keys;
mod knownhosts;
mod report;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use russh::client::{Handle, Msg};
use russh::Channel;
use tokio_util::sync::CancellationToken;

#[cfg(test)]
pub(crate) use hostkey::fingerprint;
pub(crate) use report::{Failure, Hop, Report, Status, Step, StepEvent};
#[cfg(test)]
pub(crate) use report::{WARNING_KEY_FILE_MODE, WARNING_KNOWN_HOSTS_DIFFERS, WARNING_SHA1_HOST_KEY, WARNING_SHA1_USER_KEY};

/// Bounds name resolution with the TCP connect, the handshake with authentication, and a channel.
pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_secs(15);
/// The time between `keepalive@openssh.com` requests.
pub(crate) const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);

/// What a user proves to a server with. A secret that is not there is asked for by the failure.
pub(crate) enum Credential {
    KeyFile { path: String, passphrase: Option<Secret<Vec<u8>>> },
    Agent,
    Password(Option<Secret<Vec<u8>>>),
}

/// One server to connect to.
pub(crate) struct Server {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) credential: Credential,
    /// The host key fingerprints the owner trusted.
    pub(crate) trusted: Vec<String>,
}

/// What of the user's account a connection reads.
#[derive(Clone)]
pub(crate) struct Env {
    /// The home directory with `.ssh`; empty is unknown.
    pub(crate) home: PathBuf,
    /// The socket of the ssh-agent; empty is none.
    pub(crate) agent_socket: PathBuf,
}

/// An authenticated connection, with the jump it goes through. Dropping it ends both.
pub(crate) struct Client {
    handle: Handle<handler::Callbacks>,
    stop: CancellationToken,
    ended: CancellationToken,
    via: Option<Box<Client>>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Client {
    /// Connects and authenticates, over `via` when there is a jump. Every step goes to `report`,
    /// the failed one included. A server with only `ssh-rsa` host keys gets one more try with
    /// SHA-1 allowed and a warning (SSH-15). A caller that stops waiting leaves nothing running.
    pub(crate) async fn connect(env: &Env, server: Server, via: Option<Client>, hop: Hop, report: &Arc<Report>) -> Result<Self, Failure> {
        let mut method = auth::prepare(env, server.credential, hop, report).await.map_err(|failure| report.fail(failure))?;
        let (home, trusted) = (env.home.clone(), server.trusted);
        let check = tokio::task::spawn_blocking(move || hostkey::HostCheck::load(&home, trusted, hop)).await;
        let unread = || Failure::new(Step::HostKey, hop, Code::SSHConnectFailed, "known_hosts cannot be read");
        let check = Arc::new(check.map_err(|_| unread()).and_then(|loaded| loaded).map_err(|failure| report.fail(failure))?);
        let target = Target { host: server.host, port: server.port, user: server.user, hop };
        let mut allow_sha1 = false;
        loop {
            let algorithms = check.algorithms(&target.host, target.port, allow_sha1);
            let config = Arc::new(config::client(algorithms));
            match handshake(&target, config, &check, &mut method, via.as_ref(), report).await {
                Ok((handle, stop, ended)) => return Ok(Self { handle, stop, ended, via: via.map(Box::new) }),
                Err(failure) if !allow_sha1 && failure.no_host_key_algorithm => {
                    report.warn(report::WARNING_SHA1_HOST_KEY);
                    allow_sha1 = true;
                }
                Err(failure) => return Err(failure),
            }
        }
    }

    /// Cancelled once the connection has ended, for whatever reason.
    pub(crate) fn ended(&self) -> CancellationToken {
        self.ended.clone()
    }

    /// Ends the connection and its jump now, whoever still holds it.
    pub(crate) fn close(&self) {
        self.stop.cancel();
        if let Some(via) = &self.via {
            via.close();
        }
    }

    /// A channel to `host`:`port` as the server sees them.
    pub(crate) async fn open_direct(&self, host: &str, port: u16) -> Result<Channel<Msg>, ()> {
        self.handle.channel_open_direct_tcpip(host, u32::from(port), "0.0.0.0", 0).await.map_err(|_| ())
    }

    /// Proves the server accepts channels: one `session` channel, opened and closed, with no
    /// request on it.
    pub(crate) async fn probe(&self, report: &Report) -> Result<(), Failure> {
        report.step(Step::Channel, Hop::Target, Status::Running);
        let open = tokio::time::timeout(DIAL_TIMEOUT, self.handle.channel_open_session()).await;
        let timed_out = match open {
            Ok(Ok(channel)) => {
                let _ = channel.close().await;
                report.step(Step::Channel, Hop::Target, Status::Ok);
                return Ok(());
            }
            Ok(Err(_)) => false,
            Err(_) => true,
        };
        Err(report.fail(Failure::plain(Step::Channel, Hop::Target, Code::SSHConnectFailed, timed_out)))
    }
}

struct Target {
    host: String,
    port: u16,
    user: String,
    hop: Hop,
}

type Established = (Handle<handler::Callbacks>, CancellationToken, CancellationToken);

/// One try: a transport, the key exchange with the host key check, then authentication.
async fn handshake(
    target: &Target,
    config: Arc<russh::client::Config>,
    check: &Arc<hostkey::HostCheck>,
    method: &mut auth::Method,
    via: Option<&Client>,
    report: &Arc<Report>,
) -> Result<Established, Failure> {
    let Target { host, port, user, hop } = target;
    let (port, hop) = (*port, *hop);
    let transport = match via {
        None => dial::tcp(host, port, hop, report).await?,
        Some(jump) => dial::through(jump, host, port, report).await?,
    };
    report.step(Step::Handshake, hop, Status::Running);
    let (stop, ended) = (CancellationToken::new(), CancellationToken::new());
    // Until it succeeds, leaving this function, or dropping it, ends the session task.
    let abandon = stop.clone().drop_guard();
    let verdict = Arc::new(Mutex::new(handler::Verdict::default()));
    let callbacks = handler::Callbacks {
        check: Arc::clone(check),
        host: host.clone(),
        port,
        hop,
        report: Arc::clone(report),
        verdict: Arc::clone(&verdict),
        _ended: ended.clone().drop_guard(),
    };
    let transport = guard::Guarded::new(transport, stop.clone());
    let attempt = async {
        let mut handle = russh::client::connect_stream(config, transport, callbacks).await?;
        let accepted = auth::authenticate(&mut handle, user, method, report).await?;
        Ok::<_, russh::Error>((handle, accepted))
    };
    let outcome = tokio::time::timeout(DIAL_TIMEOUT, attempt).await;
    let (timed_out, no_host_key_algorithm) = match outcome {
        Ok(Ok((handle, true))) => {
            report.step(Step::Auth, hop, Status::Ok);
            let _ = abandon.disarm();
            return Ok((handle, stop, ended));
        }
        Ok(Ok((_, false))) => (false, false),
        Ok(Err(error)) => (false, matches!(error, russh::Error::NoCommonAlgo { kind: russh::AlgorithmKind::Key, .. })),
        Err(_) => (true, false),
    };
    let mut verdict = verdict.lock().unwrap_or_else(PoisonError::into_inner);
    // A refused host key was reported by the check.
    if let Some(refused) = verdict.refused.take() {
        return Err(refused);
    }
    let failure = match verdict.reached {
        true => Failure::plain(Step::Auth, hop, Code::SSHAuthFailed, timed_out),
        false => {
            let mut failure = Failure::plain(Step::Handshake, hop, Code::SSHConnectFailed, timed_out);
            failure.no_host_key_algorithm = no_host_key_algorithm;
            failure
        }
    };
    drop(verdict);
    Err(report.fail(failure))
}
