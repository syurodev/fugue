//! Our own PostgreSQL v3 connection loop for `TestConnection` (FUG-672 part 2a).
//! Covers SSLRequest, TLS upgrade, StartupMessage, SCRAM-SHA-256[-PLUS] / MD5 authentication,
//! simple queries (`SELECT 1`, `SHOW server_version`), ErrorResponse and Terminate.

pub(crate) mod wire;

use std::sync::Arc;

use fugue_platform::errcode::Code;
use postgres_protocol::authentication;
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256};
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use rustls::ClientConfig;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;
use tokio_util::bytes::BytesMut;
use zeroize::Zeroizing;

use crate::model::{Auth, Connection};
use crate::pg::wire::{classify_error_response, parse_first_column, parse_sasl_mechanisms, read_message, PgErr};
use crate::scrub::clean_version;
use crate::testconn::TestStep;
use crate::tls::cert_hash::tls_server_end_point;
use crate::tls::server_name;

const SCRAM_SHA_256: &str = "SCRAM-SHA-256";
const SCRAM_SHA_256_PLUS: &str = "SCRAM-SHA-256-PLUS";

/// A connected PostgreSQL byte stream, either plaintext or upgraded to TLS.
pub(crate) enum PgStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl PgStream {
    async fn write_buf(&mut self, buf: &BytesMut, step: TestStep) -> Result<(), PgErr> {
        let map = |_| PgErr::new(step, Code::DatabaseUnreachable);
        match self {
            Self::Plain(s) => {
                s.write_all(buf).await.map_err(map)?;
                s.flush().await.map_err(map)
            }
            Self::Tls(s) => {
                s.write_all(buf).await.map_err(map)?;
                s.flush().await.map_err(map)
            }
        }
    }

    async fn read_msg(&mut self, buf: &mut BytesMut, step: TestStep) -> Result<(Message, Vec<u8>), PgErr> {
        match self {
            Self::Plain(s) => read_message(s, buf, step).await,
            Self::Tls(s) => read_message(s.as_mut(), buf, step).await,
        }
    }

    async fn terminate(&mut self) {
        let mut buf = BytesMut::new();
        frontend::terminate(&mut buf);
        let _ = self.write_buf(&buf, TestStep::Query).await;
    }
}

/// Sends PostgreSQL `SSLRequest` and upgrades `stream` to TLS. Never falls back to plaintext:
/// anything other than a single `b'S'` byte (including trailing buffered bytes) fails `Ssl`.
pub(crate) async fn upgrade_tls(
    mut stream: TcpStream,
    host: &str,
    tls_cfg: Arc<ClientConfig>,
) -> Result<(PgStream, Option<Vec<u8>>), PgErr> {
    let mut buf = BytesMut::new();
    frontend::ssl_request(&mut buf);
    stream.write_all(&buf).await.map_err(|_| PgErr::new(TestStep::Ssl, Code::DatabaseUnreachable))?;
    stream.flush().await.map_err(|_| PgErr::new(TestStep::Ssl, Code::DatabaseUnreachable))?;

    let mut reply = [0u8; 64];
    let n = stream.read(&mut reply).await.map_err(|_| PgErr::new(TestStep::Ssl, Code::DatabaseTLSFailed))?;
    // Any extra bytes buffered after `S` could be injected plaintext ahead of the TLS handshake.
    if n != 1 || reply[0] != b'S' {
        return Err(PgErr::new(TestStep::Ssl, Code::DatabaseTLSFailed));
    }

    let name = server_name(host).map_err(|_| PgErr::new(TestStep::Ssl, Code::DatabaseTLSFailed))?;
    let connector = TlsConnector::from(tls_cfg);
    let tls_stream = connector.connect(name, stream).await.map_err(|_| PgErr::new(TestStep::Ssl, Code::DatabaseTLSFailed))?;
    let leaf_der = tls_stream.get_ref().1.peer_certificates().and_then(|certs| certs.first()).map(|cert| cert.as_ref().to_vec());
    Ok((PgStream::Tls(Box::new(tls_stream)), leaf_der))
}

/// Sends the fixed StartupMessage (protocol 3.0) and completes authentication up to `ReadyForQuery`.
pub(crate) async fn startup_and_auth(stream: &mut PgStream, c: &Connection, password: &[u8], leaf_der: Option<&[u8]>) -> Result<(), PgErr> {
    let mut params: Vec<(&str, &str)> = Vec::with_capacity(4);
    params.push(("user", &c.settings.user));
    if !c.settings.database.is_empty() {
        params.push(("database", &c.settings.database));
    }
    // Fixed parameters: nothing comes from the process environment.
    params.push(("application_name", "fugue"));
    params.push(("client_encoding", "UTF8"));

    let mut buf = BytesMut::new();
    frontend::startup_message(params, &mut buf).map_err(|_| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    stream.write_buf(&buf, TestStep::Auth).await?;

    let mut authed = false;
    loop {
        let (msg, raw) = stream.read_msg(&mut buf, TestStep::Auth).await?;
        match msg {
            Message::AuthenticationOk => {
                if c.auth == Auth::UserPassword && !authed {
                    return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
            }
            Message::AuthenticationMd5Password(body) => {
                if c.auth == Auth::None || authed {
                    return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                let hashed = Zeroizing::new(authentication::md5_hash(c.settings.user.as_bytes(), password, body.salt()));
                let mut out = BytesMut::new();
                frontend::password_message(hashed.as_bytes(), &mut out)
                    .map_err(|_| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
                stream.write_buf(&out, TestStep::Auth).await?;
                authed = true;
            }
            Message::AuthenticationSasl(_) => {
                if c.auth == Auth::None || authed {
                    return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                run_scram(stream, &raw, password, leaf_der).await?;
                authed = true;
            }
            Message::ReadyForQuery(_) => {
                if c.auth == Auth::UserPassword && !authed {
                    return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                return Ok(());
            }
            Message::ErrorResponse(_) => return Err(classify_error_response(&raw, TestStep::Auth, password)),
            Message::ParameterStatus(_) | Message::BackendKeyData(_) | Message::NoticeResponse(_) => {}
            // Cleartext, GSS, SSPI, Kerberos, SCM or any unknown auth request is refused without
            // sending a single password byte.
            _ => return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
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

async fn run_scram(stream: &mut PgStream, raw_body: &[u8], password: &[u8], leaf_der: Option<&[u8]>) -> Result<(), PgErr> {
    let (mechanism, binding) =
        select_scram_mechanism(raw_body, leaf_der).ok_or_else(|| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    let mut scram = ScramSha256::new(password, binding);
    let mut out = BytesMut::new();
    frontend::sasl_initial_response(mechanism, scram.message(), &mut out)
        .map_err(|_| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    stream.write_buf(&out, TestStep::Auth).await?;

    let mut in_buf = BytesMut::new();
    let (msg, raw) = stream.read_msg(&mut in_buf, TestStep::Auth).await?;
    let cont = match msg {
        Message::AuthenticationSaslContinue(b) => b,
        Message::ErrorResponse(_) => return Err(classify_error_response(&raw, TestStep::Auth, password)),
        _ => return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
    };
    scram.update(cont.data()).map_err(|_| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    out.clear();
    frontend::sasl_response(scram.message(), &mut out).map_err(|_| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    stream.write_buf(&out, TestStep::Auth).await?;

    let (msg, raw) = stream.read_msg(&mut in_buf, TestStep::Auth).await?;
    let final_msg = match msg {
        Message::AuthenticationSaslFinal(b) => b,
        Message::ErrorResponse(_) => return Err(classify_error_response(&raw, TestStep::Auth, password)),
        _ => return Err(PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
    };
    // Verifies the server signature before accepting authentication.
    scram.finish(final_msg.data()).map_err(|_| PgErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    Ok(())
}

/// Runs `SELECT 1` and `SHOW server_version` using the simple query protocol, then terminates.
pub(crate) async fn ping_and_terminate(stream: &mut PgStream, password: &[u8]) -> Result<String, PgErr> {
    let one = simple_query_first_col(stream, "SELECT 1", password).await?;
    if one.as_deref() != Some(b"1") {
        return Err(PgErr::new(TestStep::Query, Code::DatabaseUnreachable));
    }
    let version_bytes = simple_query_first_col(stream, "SHOW server_version", password).await?;
    let version_raw = version_bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    stream.terminate().await;
    Ok(clean_version(&version_raw))
}

async fn simple_query_first_col(stream: &mut PgStream, sql: &str, password: &[u8]) -> Result<Option<Vec<u8>>, PgErr> {
    let mut out = BytesMut::new();
    frontend::query(sql, &mut out).map_err(|_| PgErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    stream.write_buf(&out, TestStep::Query).await?;

    let mut in_buf = BytesMut::new();
    let mut first_value: Option<Vec<u8>> = None;
    let mut query_err: Option<PgErr> = None;
    loop {
        let (msg, raw) = stream.read_msg(&mut in_buf, TestStep::Query).await?;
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
            _ => return Err(PgErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        }
    }
    if let Some(err) = query_err {
        return Err(err);
    }
    Ok(first_value)
}

#[allow(dead_code)]
fn _assert_stream_bounds<S: AsyncRead + AsyncWrite + Unpin>() {}
