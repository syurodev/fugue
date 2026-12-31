//! Shared TCP/TLS transport stream and wire error type used by PostgreSQL and MySQL engines.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use rustls::ClientConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use crate::testconn::TestStep;
use crate::tls::server_name;

/// A failure from an engine wire loop. Never holds a password, DSN, host or user.
#[derive(Debug)]
pub(crate) struct WireErr {
    pub(crate) step: TestStep,
    pub(crate) code: Code,
    /// Already scrubbed server error message, if the server sent one.
    pub(crate) server_message: String,
}

impl WireErr {
    pub(crate) fn new(step: TestStep, code: Code) -> Self {
        Self { step, code, server_message: String::new() }
    }

    pub(crate) fn with_server_message(step: TestStep, code: Code, server_message: String) -> Self {
        Self { step, code, server_message }
    }
}

/// A connected database byte stream, either plaintext or upgraded to TLS.
pub(crate) enum DbStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl DbStream {
    pub(crate) fn is_tls(&self) -> bool {
        matches!(self, Self::Tls(_))
    }

    pub(crate) async fn write_all_flush(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => {
                s.write_all(buf).await?;
                s.flush().await
            }
            Self::Tls(s) => {
                s.write_all(buf).await?;
                s.flush().await
            }
        }
    }

    pub(crate) async fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => s.read_exact(buf).await.map(|_| ()),
            Self::Tls(s) => s.read_exact(buf).await.map(|_| ()),
        }
    }
}

/// Upgrades a plaintext `TcpStream` to TLS using the real database host name (never `127.0.0.1`).
/// Returns the TLS stream and the leaf certificate DER bytes (for channel binding).
pub(crate) async fn upgrade_tls_stream(
    stream: TcpStream,
    host: &str,
    tls_cfg: Arc<ClientConfig>,
) -> Result<(DbStream, Option<Vec<u8>>), WireErr> {
    let name = server_name(host).map_err(|_| WireErr::new(TestStep::Ssl, Code::DatabaseTLSFailed))?;
    let connector = TlsConnector::from(tls_cfg);
    let tls_stream = connector.connect(name, stream).await.map_err(|_| WireErr::new(TestStep::Ssl, Code::DatabaseTLSFailed))?;
    let leaf_der = tls_stream.get_ref().1.peer_certificates().and_then(|certs| certs.first()).map(|cert| cert.as_ref().to_vec());
    Ok((DbStream::Tls(Box::new(tls_stream)), leaf_der))
}
