//! Our own MySQL/MariaDB connection loop for `TestConnection` (FUG-672 part 2b).
//! Covers server greeting, SSLRequest, TLS upgrade, guarded authentication (max 1 switch),
//! `SELECT 1`, `SELECT VERSION()`, OK/ERR classification, and `COM_QUIT`.

pub(crate) mod auth;
pub(crate) mod packet;
pub(crate) mod query;
pub(crate) mod rsa;

use std::sync::Arc;

use fugue_platform::errcode::Code;
use mysql_common::constants::CapabilityFlags;
use rustls::ClientConfig;
use tokio::net::TcpStream;

use crate::model::{Connection, SslMode};
use crate::mysql::auth::{client_caps, handshake_and_auth, send_ssl_request, Greeting};
use crate::mysql::packet::PacketIo;
use crate::mysql::query::ping_and_quit;
use crate::testconn::{fail_with, StepEvent, TestResult, TestStep, CONNECT_TIMEOUT};
use crate::transport::WireErr;

/// Runs the SSL, Auth, Database and Query steps for a MySQL/MariaDB connection.
pub(crate) async fn run_test(
    stream: TcpStream,
    c: &Connection,
    password: &[u8],
    tls_cfg: Option<Arc<ClientConfig>>,
    emit: &mut impl FnMut(StepEvent),
) -> TestResult {
    let mut io = PacketIo::plain(stream);
    let (greeting, caps, deprecate_eof) = if let Some(cfg) = tls_cfg {
        let ssl_step = tokio::time::timeout(CONNECT_TIMEOUT, read_greeting_and_upgrade(io, c, password, cfg)).await;
        match ssl_step {
            Ok(Ok((upgraded, g, caps, dep))) => {
                emit(StepEvent::ok(TestStep::Ssl));
                io = upgraded;
                (g, caps, dep)
            }
            Ok(Err(err)) => return fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
            Err(_) => return fail_with(StepEvent::failed(TestStep::Ssl, Code::DatabaseTimeout), String::new(), emit),
        }
    } else {
        emit(StepEvent::ok(TestStep::Ssl));
        let greet = tokio::time::timeout(CONNECT_TIMEOUT, async {
            let pkt = io.read_packet(TestStep::Auth).await?;
            Greeting::parse(&pkt, TestStep::Auth, password)
        })
        .await;
        match greet {
            Ok(Ok(g)) => {
                let (caps, dep) = client_caps(&g, c);
                (g, caps, dep)
            }
            Ok(Err(err)) => return fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
            Err(_) => return fail_with(StepEvent::failed(TestStep::Auth, Code::DatabaseTimeout), String::new(), emit),
        }
    };

    let auth_res = tokio::time::timeout(CONNECT_TIMEOUT, handshake_and_auth(&mut io, &greeting, caps, c, password)).await;
    match auth_res {
        Ok(Ok(())) => {
            emit(StepEvent::ok(TestStep::Auth));
            emit(StepEvent::ok(TestStep::Database));
        }
        Ok(Err(WireErr { step: TestStep::Database, code, server_message })) => {
            emit(StepEvent::ok(TestStep::Auth));
            return fail_with(StepEvent::failed(TestStep::Database, code), server_message, emit);
        }
        Ok(Err(err)) => return fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
        Err(_) => return fail_with(StepEvent::failed(TestStep::Auth, Code::DatabaseTimeout), String::new(), emit),
    }

    match tokio::time::timeout(CONNECT_TIMEOUT, ping_and_quit(&mut io, deprecate_eof, password)).await {
        Ok(Ok(server_version)) => {
            emit(StepEvent::ok(TestStep::Query));
            TestResult { ok: true, failed: None, server_version, server_message: String::new() }
        }
        Ok(Err(err)) => fail_with(StepEvent::failed(err.step, err.code), err.server_message, emit),
        Err(_) => fail_with(StepEvent::failed(TestStep::Query, Code::DatabaseTimeout), String::new(), emit),
    }
}

async fn read_greeting_and_upgrade(
    mut io: PacketIo,
    c: &Connection,
    password: &[u8],
    tls_cfg: Arc<ClientConfig>,
) -> Result<(PacketIo, Greeting, CapabilityFlags, bool), WireErr> {
    let pkt = io.read_packet(TestStep::Ssl).await?;
    let greeting = Greeting::parse(&pkt, TestStep::Ssl, password)?;
    if c.ssl_mode != SslMode::Disable && !greeting.server_caps.contains(CapabilityFlags::CLIENT_SSL) {
        return Err(WireErr::new(TestStep::Ssl, Code::DatabaseTLSFailed));
    }
    let (caps, deprecate_eof) = client_caps(&greeting, c);
    send_ssl_request(&mut io, caps).await?;
    let upgraded = io.upgrade_tls(&c.settings.host, tls_cfg).await?;
    Ok((upgraded, greeting, caps, deprecate_eof))
}
