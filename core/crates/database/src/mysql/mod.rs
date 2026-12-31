//! Our own MySQL/MariaDB connection loop (FUG-672 parts 2b & 2c).
//! Covers server greeting, SSLRequest, TLS upgrade, guarded authentication (max 1 switch),
//! simple queries (`SELECT 1`, `SELECT VERSION()`, `ListDatabases`), OK/ERR classification, and `COM_QUIT`.

pub(crate) mod auth;
pub(crate) mod packet;
pub(crate) mod query;
pub(crate) mod rsa;

use std::sync::Arc;

use fugue_platform::errcode::Code;
use mysql_common::constants::CapabilityFlags;
use rustls::ClientConfig;
use tokio::net::TcpStream;

use crate::connect::ConnectFail;
use crate::model::{Connection, SslMode};
use crate::mysql::auth::{client_caps, handshake_and_auth, send_ssl_request, Greeting};
use crate::mysql::packet::PacketIo;
use crate::testconn::{StepEvent, TestStep, CONNECT_TIMEOUT};
use crate::transport::WireErr;

/// Runs greeting, optional TLS upgrade, and authentication on `stream`.
/// On success returns the authenticated `PacketIo` and whether `CLIENT_DEPRECATE_EOF` was negotiated.
pub(crate) async fn connect(
    stream: TcpStream,
    c: &Connection,
    password: &[u8],
    tls_cfg: Option<Arc<ClientConfig>>,
    emit: &mut impl FnMut(StepEvent),
) -> Result<(PacketIo, bool), ConnectFail> {
    let mut io = PacketIo::plain(stream);
    let (greeting, caps, deprecate_eof) = if let Some(cfg) = tls_cfg {
        let ssl_step = tokio::time::timeout(CONNECT_TIMEOUT, read_greeting_and_upgrade(io, c, password, cfg)).await;
        match ssl_step {
            Ok(Ok((upgraded, g, caps, dep))) => {
                emit(StepEvent::ok(TestStep::Ssl));
                io = upgraded;
                (g, caps, dep)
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
            Ok(Err(err)) => return Err(ConnectFail::from_wire(err)),
            Err(_) => {
                return Err(ConnectFail {
                    step: TestStep::Auth,
                    code: Code::DatabaseTimeout,
                    tunnel_code: None,
                    server_message: String::new(),
                })
            }
        }
    };

    match tokio::time::timeout(CONNECT_TIMEOUT, handshake_and_auth(&mut io, &greeting, caps, c, password)).await {
        Ok(Ok(())) => {
            emit(StepEvent::ok(TestStep::Auth));
            emit(StepEvent::ok(TestStep::Database));
            Ok((io, deprecate_eof))
        }
        Ok(Err(WireErr { step: TestStep::Database, code, server_message })) => {
            emit(StepEvent::ok(TestStep::Auth));
            Err(ConnectFail { step: TestStep::Database, code, tunnel_code: None, server_message })
        }
        Ok(Err(err)) => Err(ConnectFail::from_wire(err)),
        Err(_) => Err(ConnectFail { step: TestStep::Auth, code: Code::DatabaseTimeout, tunnel_code: None, server_message: String::new() }),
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
