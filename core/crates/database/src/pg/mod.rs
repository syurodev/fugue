//! Our own PostgreSQL v3 connection loop for `TestConnection` (FUG-672 part 2a).
//! Covers SSLRequest, TLS upgrade, StartupMessage, SCRAM-SHA-256[-PLUS] / MD5 authentication,
//! simple queries (`SELECT 1`, `SHOW server_version`), ErrorResponse and Terminate.

pub(crate) mod export_stream;
pub(crate) mod params;
pub(crate) mod portal;
pub(crate) mod query;
pub(crate) mod stream;
pub(crate) mod types;
pub(crate) mod value;
pub(crate) mod wire;

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use postgres_protocol::authentication;
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256};
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use rustls::ClientConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::bytes::BytesMut;
use zeroize::Zeroizing;

use crate::connect::{dial_tcp, open_tunnel};
use crate::databases::{accept_database_name, MAX_DATABASE_NAMES, PG_LIST_DATABASES_SQL};
use crate::model::{Auth, Connection};
use crate::pg::wire::{classify_error_response, parse_first_column, parse_sasl_mechanisms, read_message};
use crate::ports::SshConfigs;
use crate::scrub::clean_version;
use crate::testconn::TestStep;
use crate::tls::cert_hash::tls_server_end_point;
use crate::transport::{upgrade_tls_stream, DbStream, WireErr};

const SCRAM_SHA_256: &str = "SCRAM-SHA-256";
const SCRAM_SHA_256_PLUS: &str = "SCRAM-SHA-256-PLUS";
/// Bound for opening a cancel connection, sending `CancelRequest`, and waiting for server EOF.
pub(crate) const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

/// Session-level server state captured from `BackendKeyData`, `ParameterStatus`, and `ReadyForQuery`.
#[derive(Clone, Default)]
pub(crate) struct PgSessionState {
    pub(crate) process_id: i32,
    pub(crate) secret_key: i32,
    pub(crate) has_backend_key: bool,
    pub(crate) client_encoding: String,
    pub(crate) standard_conforming_strings: String,
    pub(crate) tx_status: u8,
}

impl PgSessionState {
    pub(crate) fn apply_parameter_status(&mut self, name: &str, value: &str) {
        match name {
            "client_encoding" => self.client_encoding = value.to_owned(),
            "standard_conforming_strings" => self.standard_conforming_strings = value.to_owned(),
            _ => {}
        }
    }

    /// True iff the server reads SQL with the encoding and quoting rules the classifier assumes.
    pub(crate) fn is_trusted(&self) -> bool {
        self.client_encoding == "UTF8" && self.standard_conforming_strings == "on"
    }
}

pub(crate) async fn write_buf(stream: &mut DbStream, buf: &BytesMut, step: TestStep) -> Result<(), WireErr> {
    stream.write_all_flush(buf).await.map_err(|_| WireErr::new(step, Code::DatabaseUnreachable))
}

pub(crate) async fn read_msg(stream: &mut DbStream, buf: &mut BytesMut, step: TestStep) -> Result<(Message, Vec<u8>), WireErr> {
    match stream {
        DbStream::Plain(s) => read_message(s, buf, step).await,
        DbStream::Tls(s) => read_message(s.as_mut(), buf, step).await,
    }
}

pub(crate) async fn terminate_conn(stream: &mut DbStream) {
    let mut buf = BytesMut::new();
    frontend::terminate(&mut buf);
    let _ = tokio::time::timeout(crate::session::TERMINATE_TIMEOUT, write_buf(stream, &buf, TestStep::Query)).await;
}

/// Sends a PostgreSQL `CancelRequest` on a dedicated connection (with the session's TLS mode and
/// its own `TunnelForward`) and waits up to [`CANCEL_TIMEOUT`] for the server to close it so a
/// late cancel cannot hit the next statement (Rule 5). Returns `true` only when the server closed
/// the cancel connection (EOF or TLS `UnexpectedEof` without `close_notify`).
pub(crate) async fn send_cancel_request(
    ssh: Option<&dyn SshConfigs>,
    c: &Connection,
    tls_cfg: Option<Arc<ClientConfig>>,
    process_id: i32,
    secret_key: i32,
) -> bool {
    let res = tokio::time::timeout(CANCEL_TIMEOUT, async move {
        let Ok(forward) = open_tunnel(ssh, c, &c.scope.workspace_id, 1).await else { return false };
        let Ok(tcp) = dial_tcp(c, forward.as_ref()).await else { return false };
        let mut stream = if let Some(cfg) = tls_cfg {
            let Ok((upgraded, _)) = upgrade_tls(tcp, &c.settings.host, cfg).await else { return false };
            upgraded
        } else {
            DbStream::Plain(tcp)
        };
        let mut buf = BytesMut::new();
        frontend::cancel_request(process_id, secret_key, &mut buf);
        if write_buf(&mut stream, &buf, TestStep::Query).await.is_err() {
            return false;
        }
        // Wait until the server closes the cancel connection (bounded by outer timeout).
        let mut drain = [0u8; 64];
        let saw_eof = loop {
            let read = match &mut stream {
                DbStream::Plain(s) => s.read(&mut drain).await,
                DbStream::Tls(s) => s.read(&mut drain).await,
            };
            match read {
                Ok(0) => break true,
                // TLS servers often close TCP after CancelRequest without sending close_notify.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break true,
                Err(_) => break false,
                Ok(_) => {}
            }
        };
        drop(stream);
        drop(forward);
        saw_eof
    })
    .await;
    res.unwrap_or(false)
}

/// Sends PostgreSQL `SSLRequest` and upgrades `stream` to TLS. Never falls back to plaintext:
/// anything other than a single `b'S'` byte (including trailing buffered bytes) fails `Ssl`.
pub(crate) async fn upgrade_tls(
    mut stream: TcpStream,
    host: &str,
    tls_cfg: Arc<ClientConfig>,
) -> Result<(DbStream, Option<Vec<u8>>), WireErr> {
    let mut buf = BytesMut::new();
    frontend::ssl_request(&mut buf);
    stream.write_all(&buf).await.map_err(|_| WireErr::new(TestStep::Ssl, Code::DatabaseUnreachable))?;
    stream.flush().await.map_err(|_| WireErr::new(TestStep::Ssl, Code::DatabaseUnreachable))?;

    let mut reply = [0u8; 64];
    let n = stream.read(&mut reply).await.map_err(|_| WireErr::new(TestStep::Ssl, Code::DatabaseTLSFailed))?;
    // Any extra bytes buffered after `S` could be injected plaintext ahead of the TLS handshake.
    if n != 1 || reply[0] != b'S' {
        return Err(WireErr::new(TestStep::Ssl, Code::DatabaseTLSFailed));
    }

    upgrade_tls_stream(stream, host, tls_cfg).await
}

/// Sends the fixed StartupMessage (protocol 3.0) and completes authentication up to `ReadyForQuery`.
pub(crate) async fn startup_and_auth(
    stream: &mut DbStream,
    c: &Connection,
    password: &[u8],
    leaf_der: Option<&[u8]>,
) -> Result<PgSessionState, WireErr> {
    let mut params: Vec<(&str, &str)> = Vec::with_capacity(4);
    params.push(("user", &c.settings.user));
    if !c.settings.database.is_empty() {
        params.push(("database", &c.settings.database));
    }
    // Fixed parameters: nothing comes from the process environment.
    params.push(("application_name", "fugue"));
    params.push(("client_encoding", "UTF8"));

    let mut buf = BytesMut::new();
    frontend::startup_message(params, &mut buf).map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    write_buf(stream, &buf, TestStep::Auth).await?;

    let mut authed = false;
    let mut saw_auth_ok = false;
    let mut state = PgSessionState::default();
    loop {
        let (msg, raw) = read_msg(stream, &mut buf, TestStep::Auth).await?;
        match msg {
            Message::AuthenticationOk => {
                if c.auth == Auth::UserPassword && !authed {
                    return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                saw_auth_ok = true;
            }
            Message::AuthenticationMd5Password(body) => {
                if c.auth == Auth::None || authed {
                    return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                let hashed = Zeroizing::new(authentication::md5_hash(c.settings.user.as_bytes(), password, body.salt()));
                let mut out = BytesMut::new();
                frontend::password_message(hashed.as_bytes(), &mut out)
                    .map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
                write_buf(stream, &out, TestStep::Auth).await?;
                authed = true;
            }
            Message::AuthenticationSasl(_) => {
                if c.auth == Auth::None || authed {
                    return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                run_scram(stream, &raw, password, leaf_der).await?;
                authed = true;
            }
            Message::ReadyForQuery(rfq) => {
                if !saw_auth_ok || (c.auth == Auth::UserPassword && !authed) {
                    return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                state.tx_status = rfq.status();
                return Ok(state);
            }
            Message::ErrorResponse(_) => return Err(classify_error_response(&raw, TestStep::Auth, password)),
            Message::ParameterStatus(ps) => {
                if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                    state.apply_parameter_status(name, val);
                }
            }
            Message::BackendKeyData(key) => {
                state.process_id = key.process_id();
                state.secret_key = key.secret_key();
                state.has_backend_key = true;
            }
            Message::NoticeResponse(_) => {}
            // Cleartext, GSS, SSPI, Kerberos, SCM or any unknown auth request is refused without
            // sending a single password byte.
            _ => return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
        }
    }
}

fn select_scram_mechanism(raw_body: &[u8], leaf_der: Option<&[u8]>) -> Option<(&'static str, ChannelBinding)> {
    let mut has_plain = false;
    let mut has_plus = false;
    for m in parse_sasl_mechanisms(raw_body) {
        match m {
            SCRAM_SHA_256_PLUS => has_plus = true,
            SCRAM_SHA_256 => has_plain = true,
            _ => {}
        }
    }
    if has_plus {
        if let Some(der) = leaf_der {
            return Some((SCRAM_SHA_256_PLUS, ChannelBinding::tls_server_end_point(tls_server_end_point(der))));
        }
    }
    if has_plain {
        let cb = if leaf_der.is_some() { ChannelBinding::unrequested() } else { ChannelBinding::unsupported() };
        return Some((SCRAM_SHA_256, cb));
    }
    None
}

async fn run_scram(stream: &mut DbStream, raw_body: &[u8], password: &[u8], leaf_der: Option<&[u8]>) -> Result<(), WireErr> {
    let (mechanism, binding) =
        select_scram_mechanism(raw_body, leaf_der).ok_or_else(|| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    let mut scram = ScramSha256::new(password, binding);
    let mut out = BytesMut::new();
    frontend::sasl_initial_response(mechanism, scram.message(), &mut out)
        .map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    write_buf(stream, &out, TestStep::Auth).await?;

    let mut in_buf = BytesMut::new();
    let (msg, raw) = read_msg(stream, &mut in_buf, TestStep::Auth).await?;
    let cont = match msg {
        Message::AuthenticationSaslContinue(b) => b,
        Message::ErrorResponse(_) => return Err(classify_error_response(&raw, TestStep::Auth, password)),
        _ => return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
    };
    scram.update(cont.data()).map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    out.clear();
    frontend::sasl_response(scram.message(), &mut out).map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    write_buf(stream, &out, TestStep::Auth).await?;

    let (msg, raw) = read_msg(stream, &mut in_buf, TestStep::Auth).await?;
    let final_msg = match msg {
        Message::AuthenticationSaslFinal(b) => b,
        Message::ErrorResponse(_) => return Err(classify_error_response(&raw, TestStep::Auth, password)),
        _ => return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
    };
    // Verifies the server signature before accepting authentication.
    scram.finish(final_msg.data()).map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    Ok(())
}

/// Runs `SELECT 1` and `SHOW server_version` using the simple query protocol without cutting or
/// terminating so callers that mask text can mask before `clean_version` truncates.
pub(crate) async fn ping_raw(stream: &mut DbStream, password: &[u8]) -> Result<String, WireErr> {
    let one = simple_query_first_col(stream, "SELECT 1", password).await?;
    if one.as_deref() != Some(b"1") {
        return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable));
    }
    let version_bytes = simple_query_first_col(stream, "SHOW server_version", password).await?;
    Ok(version_bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default())
}

/// Runs `SELECT 1` and `SHOW server_version` using the simple query protocol, then terminates.
pub(crate) async fn ping_and_terminate(stream: &mut DbStream, password: &[u8]) -> Result<String, WireErr> {
    let version = ping_raw(stream, password).await?;
    terminate_conn(stream).await;
    Ok(clean_version(&version))
}

/// Lists databases accessible to the user. Returns `(names, ready)` where `ready` is `false`
/// when the row cap was reached before `ReadyForQuery` (caller must drop the connection).
pub(crate) async fn list_databases(stream: &mut DbStream, password: &[u8]) -> Result<(Vec<String>, bool), WireErr> {
    let mut out = BytesMut::new();
    frontend::query(PG_LIST_DATABASES_SQL, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    write_buf(stream, &out, TestStep::Query).await?;

    let mut in_buf = BytesMut::new();
    let mut names = Vec::new();
    let mut rows_seen = 0usize;
    let mut query_err: Option<WireErr> = None;
    loop {
        let (msg, raw) = read_msg(stream, &mut in_buf, TestStep::Query).await?;
        match msg {
            Message::DataRow(_) => {
                rows_seen += 1;
                if let Some(bytes) = parse_first_column(&raw) {
                    if let Some(name) = accept_database_name(&bytes) {
                        names.push(name);
                    }
                }
                if rows_seen >= MAX_DATABASE_NAMES {
                    // Stop without draining remaining rows; caller drops the connection.
                    return Ok((names, false));
                }
            }
            Message::ErrorResponse(_) => {
                query_err = Some(classify_error_response(&raw, TestStep::Query, password));
            }
            Message::ReadyForQuery(_) => break,
            Message::RowDescription(_)
            | Message::CommandComplete(_)
            | Message::EmptyQueryResponse
            | Message::ParameterStatus(_)
            | Message::NoticeResponse(_) => {}
            _ => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        }
    }
    if let Some(err) = query_err {
        return Err(err);
    }
    Ok((names, true))
}

async fn simple_query_first_col(stream: &mut DbStream, sql: &str, password: &[u8]) -> Result<Option<Vec<u8>>, WireErr> {
    let mut out = BytesMut::new();
    frontend::query(sql, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    write_buf(stream, &out, TestStep::Query).await?;

    let mut in_buf = BytesMut::new();
    let mut first_value: Option<Vec<u8>> = None;
    let mut query_err: Option<WireErr> = None;
    loop {
        let (msg, raw) = read_msg(stream, &mut in_buf, TestStep::Query).await?;
        match msg {
            Message::DataRow(_) if first_value.is_none() => {
                first_value = parse_first_column(&raw);
            }
            Message::ErrorResponse(_) => {
                query_err = Some(classify_error_response(&raw, TestStep::Query, password));
            }
            Message::ReadyForQuery(_) => break,
            Message::RowDescription(_)
            | Message::DataRow(_)
            | Message::CommandComplete(_)
            | Message::EmptyQueryResponse
            | Message::ParameterStatus(_)
            | Message::NoticeResponse(_) => {}
            _ => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        }
    }
    if let Some(err) = query_err {
        return Err(err);
    }
    Ok(first_value)
}
