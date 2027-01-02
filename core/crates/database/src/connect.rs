//! Shared connection establishment path (tunnel, TCP, TLS, authentication) used by both
//! `TestConnection` and the connection pool.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use rustls::ClientConfig;
use tokio::net::TcpStream;
use zeroize::Zeroizing;

use crate::model::{Connection, Engine, SslMode};
use crate::mysql;
use crate::mysql::packet::PacketIo;
use crate::pg;
use crate::ports::{SshConfigs, TunnelForward};
use crate::testconn::{StepEvent, TestStep, TestStepStatus, CONNECT_TIMEOUT};
use crate::tls;
use crate::transport::{DbStream, WireErr};
use crate::validate::is_loopback_host;

/// Borrowed database and TLS client-key passwords passed into connection establishment.
#[derive(Clone, Copy)]
pub(crate) struct ConnSecrets<'a> {
    pub(crate) password: &'a [u8],
    pub(crate) key_password: &'a [u8],
}

/// Owned, zeroizing pair of database and TLS client-key passwords.
#[derive(Clone)]
pub(crate) struct OwnedSecrets {
    pub(crate) password: Zeroizing<Vec<u8>>,
    pub(crate) key_password: Zeroizing<Vec<u8>>,
}

impl OwnedSecrets {
    pub(crate) fn as_conn(&self) -> ConnSecrets<'_> {
        ConnSecrets { password: &self.password, key_password: &self.key_password }
    }
}

/// How many times a pool retries opening a tunnel forward on retryable SSH errors,
/// matching Go's `internal/database/connect.go`.
pub(crate) const FORWARD_ATTEMPTS: usize = 3;
/// Initial backoff between retryable forward attempts; doubles each retry.
pub(crate) const FORWARD_BACKOFF: Duration = Duration::from_secs(1);

/// Engine-specific live connection stream owned by a pool slot or a `TestConnection` run.
pub(crate) enum RawConn {
    Postgres { stream: DbStream, state: pg::PgSessionState },
    MySql { io: PacketIo, deprecate_eof: bool },
}

/// An authenticated connection paired with its own SSH tunnel forward (if any).
/// Dropping this value drops the socket and releases the tunnel forward.
pub(crate) struct DbConn {
    pub(crate) raw: RawConn,
    pub(crate) forward: Option<TunnelForward>,
}

/// Failure during connection establishment. Never carries a password, DSN, host or user.
pub(crate) struct ConnectFail {
    pub(crate) step: TestStep,
    pub(crate) code: Code,
    pub(crate) tunnel_code: Option<Code>,
    pub(crate) server_message: String,
}

impl ConnectFail {
    pub(crate) fn from_wire(err: WireErr) -> Self {
        Self { step: err.step, code: err.code, tunnel_code: None, server_message: err.server_message }
    }

    pub(crate) fn step_event(&self) -> StepEvent {
        StepEvent { step: self.step, status: TestStepStatus::Failed, error_code: Some(self.code), tunnel_error_code: self.tunnel_code }
    }
}

/// Fixed user-facing sentence for a connection error code (matches Go `internal/database/errors.go`).
/// Never includes server text, host, user or password.
pub(crate) fn connect_message(code: Code) -> &'static str {
    match code {
        Code::DatabaseAuthFailed => "the database server refused the user or the authentication method",
        Code::DatabaseDBNotFound => "the database does not exist on the server",
        Code::DatabaseTLSFailed => "the TLS handshake with the database server failed",
        Code::DatabaseTimeout => "the database server did not answer in time",
        Code::DatabaseTunnelFailed => "the SSH tunnel to the database could not be opened",
        Code::DatabasePasswordRequired => "the connection needs a password",
        Code::DatabaseFileInvalid => "the TLS certificate or key file is not valid",
        Code::Canceled => "the connection attempt was canceled",
        _ => "the database server could not be reached",
    }
}

/// Whether another `forward` attempt may succeed (matches Go `retryableTunnel`).
fn retryable_tunnel(code: Code) -> bool {
    matches!(code, Code::SSHConnectFailed | Code::Unavailable)
}

pub(crate) async fn open_tunnel(
    ssh: Option<&dyn SshConfigs>,
    c: &Connection,
    tunnel_scope: &str,
    attempts: usize,
) -> Result<Option<TunnelForward>, ConnectFail> {
    if c.settings.ssh_config_id.is_empty() {
        return Ok(None);
    }
    let Some(ssh) = ssh else {
        return Err(ConnectFail {
            step: TestStep::Tunnel,
            code: Code::DatabaseTunnelFailed,
            tunnel_code: None,
            server_message: String::new(),
        });
    };
    let tries = attempts.max(1);
    let mut last_code: Option<Code> = None;
    for attempt in 0..tries {
        if attempt > 0 {
            let shift = u32::try_from(attempt - 1).unwrap_or(0);
            tokio::time::sleep(FORWARD_BACKOFF.saturating_mul(1u32 << shift.min(4))).await;
        }
        match tokio::time::timeout(CONNECT_TIMEOUT, ssh.forward(&c.settings.ssh_config_id, tunnel_scope, &c.settings.host, c.port)).await {
            Ok(Ok(fwd)) => return Ok(Some(fwd)),
            Ok(Err(err)) => {
                let code = err.code();
                last_code = Some(code);
                if !retryable_tunnel(code) {
                    break;
                }
            }
            Err(_) => {
                last_code = None;
                break;
            }
        }
    }
    Err(ConnectFail { step: TestStep::Tunnel, code: Code::DatabaseTunnelFailed, tunnel_code: last_code, server_message: String::new() })
}

pub(crate) async fn dial_tcp(c: &Connection, forward: Option<&TunnelForward>) -> Result<TcpStream, ConnectFail> {
    let direct = forward.is_none();
    let res = match forward {
        Some(fwd) => tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(fwd.address())).await,
        None => tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((c.settings.host.as_str(), c.port))).await,
    };
    match res {
        Ok(Ok(stream)) => {
            if direct && is_loopback_host(&c.settings.host) && !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
                return Err(ConnectFail {
                    step: TestStep::Tcp,
                    code: Code::DatabaseUnreachable,
                    tunnel_code: None,
                    server_message: String::new(),
                });
            }
            Ok(stream)
        }
        Ok(Err(_)) => {
            Err(ConnectFail { step: TestStep::Tcp, code: Code::DatabaseUnreachable, tunnel_code: None, server_message: String::new() })
        }
        Err(_) => Err(ConnectFail { step: TestStep::Tcp, code: Code::DatabaseTimeout, tunnel_code: None, server_message: String::new() }),
    }
}

async fn build_tls(c: &Connection, home: &Path, key_password: &[u8]) -> Result<Option<Arc<ClientConfig>>, ConnectFail> {
    if c.ssl_mode == SslMode::Disable {
        return Ok(None);
    }
    let (conn_clone, home_owned) = (c.clone(), home.to_path_buf());
    let key_pw = Zeroizing::new(key_password.to_vec());
    match tokio::task::spawn_blocking(move || tls::build_config_blocking(&conn_clone, &home_owned, &key_pw)).await {
        Ok(Ok(cfg)) => Ok(Some(cfg)),
        Ok(Err(err)) => {
            let code = if err.code() == Code::DatabaseFileInvalid { Code::DatabaseFileInvalid } else { Code::DatabaseTLSFailed };
            Err(ConnectFail { step: TestStep::Ssl, code, tunnel_code: None, server_message: String::new() })
        }
        Err(_) => Err(ConnectFail { step: TestStep::Ssl, code: Code::DatabaseTLSFailed, tunnel_code: None, server_message: String::new() }),
    }
}

async fn connect_postgres(
    stream: TcpStream,
    c: &Connection,
    password: &[u8],
    tls_cfg: Option<Arc<ClientConfig>>,
    emit: &mut impl FnMut(StepEvent),
) -> Result<(DbStream, pg::PgSessionState), ConnectFail> {
    let (mut pg_stream, leaf_der) = if let Some(cfg) = tls_cfg {
        match tokio::time::timeout(CONNECT_TIMEOUT, pg::upgrade_tls(stream, &c.settings.host, cfg)).await {
            Ok(Ok(upgraded)) => {
                emit(StepEvent::ok(TestStep::Ssl));
                upgraded
            }
            Ok(Err(err)) => return Err(ConnectFail::from_wire(err)),
            Err(_) => {
                return Err(ConnectFail {
                    step: TestStep::Ssl,
                    code: Code::DatabaseTimeout,
                    tunnel_code: None,
                    server_message: String::new(),
                })
            }
        }
    } else {
        emit(StepEvent::ok(TestStep::Ssl));
        (DbStream::Plain(stream), None)
    };

    match tokio::time::timeout(CONNECT_TIMEOUT, pg::startup_and_auth(&mut pg_stream, c, password, leaf_der.as_deref())).await {
        Ok(Ok(state)) => {
            emit(StepEvent::ok(TestStep::Auth));
            emit(StepEvent::ok(TestStep::Database));
            Ok((pg_stream, state))
        }
        Ok(Err(WireErr { step: TestStep::Database, code, server_message })) => {
            emit(StepEvent::ok(TestStep::Auth));
            Err(ConnectFail { step: TestStep::Database, code, tunnel_code: None, server_message })
        }
        Ok(Err(err)) => Err(ConnectFail::from_wire(err)),
        Err(_) => Err(ConnectFail { step: TestStep::Auth, code: Code::DatabaseTimeout, tunnel_code: None, server_message: String::new() }),
    }
}

/// Opens one authenticated database connection (tunnel, TCP, TLS, auth).
/// `tunnel_scope` is passed to `SshConfigs::forward`: pools always pass the connection's own scope.
pub(crate) async fn connect_once(
    ssh: Option<&dyn SshConfigs>,
    c: &Connection,
    tunnel_scope: &str,
    secrets: ConnSecrets<'_>,
    home: &Path,
    forward_attempts: usize,
    emit: &mut impl FnMut(StepEvent),
) -> Result<DbConn, ConnectFail> {
    let (conn, _) = connect_once_with_tls(ssh, c, tunnel_scope, secrets, home, forward_attempts, emit).await?;
    Ok(conn)
}

/// Opens one authenticated database connection and also returns the built TLS config so a
/// PostgreSQL session can reuse it for `CancelRequest` connections.
pub(crate) async fn connect_once_with_tls(
    ssh: Option<&dyn SshConfigs>,
    c: &Connection,
    tunnel_scope: &str,
    secrets: ConnSecrets<'_>,
    home: &Path,
    forward_attempts: usize,
    emit: &mut impl FnMut(StepEvent),
) -> Result<(DbConn, Option<Arc<ClientConfig>>), ConnectFail> {
    let forward = open_tunnel(ssh, c, tunnel_scope, forward_attempts).await?;
    if forward.is_some() {
        emit(StepEvent::ok(TestStep::Tunnel));
    }
    let stream = dial_tcp(c, forward.as_ref()).await?;
    emit(StepEvent::ok(TestStep::Tcp));

    let tls_cfg = build_tls(c, home, secrets.key_password).await?;
    let raw = match c.engine {
        Engine::Postgres => {
            let (stream, state) = connect_postgres(stream, c, secrets.password, tls_cfg.clone(), emit).await?;
            RawConn::Postgres { stream, state }
        }
        Engine::MySql => {
            let (io, deprecate_eof) = mysql::connect(stream, c, secrets.password, tls_cfg.clone(), emit).await?;
            RawConn::MySql { io, deprecate_eof }
        }
    };
    Ok((DbConn { raw, forward }, tls_cfg))
}
