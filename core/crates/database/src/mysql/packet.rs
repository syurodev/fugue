//! Bounded MySQL/MariaDB packet reader/writer and ERR packet classifier.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use rustls::ClientConfig;
use tokio::net::TcpStream;
use zeroize::Zeroizing;

use crate::databases::ListErr;
use crate::scrub::scrub;
use crate::testconn::TestStep;
use crate::transport::{upgrade_tls_stream, DbStream, WireErr};

/// Maximum MySQL packet payload accepted from a server (1 MiB).
pub(crate) const MAX_MYSQL_PACKET_BYTES: usize = 1024 * 1024;

/// A split-packet length marker (`0xFFFFFF`). Refused before allocation.
const SPLIT_PACKET_LEN: usize = 0xFF_FFFF;

// MySQL server error numbers mapped to stable Fugue codes.
const ERR_ACCESS_DENIED_DB: u16 = 1044;
const ERR_ACCESS_DENIED: u16 = 1045;
const ERR_UNKNOWN_DB: u16 = 1049;
const ERR_HOST_NOT_ALLOWED: u16 = 1130;

/// Packet-framed MySQL byte stream with strict sequence-id checking.
pub(crate) struct PacketIo {
    stream: DbStream,
    seq: u8,
}

impl PacketIo {
    pub(crate) fn plain(stream: TcpStream) -> Self {
        Self { stream: DbStream::Plain(stream), seq: 0 }
    }

    pub(crate) fn is_tls(&self) -> bool {
        self.stream.is_tls()
    }

    /// Resets the sequence counter before sending a new command (`COM_QUERY`, `COM_QUIT`).
    pub(crate) fn reset_seq(&mut self) {
        self.seq = 0;
    }

    /// Upgrades the underlying plaintext TCP stream to TLS, preserving `self.seq`.
    pub(crate) async fn upgrade_tls(self, host: &str, tls_cfg: Arc<ClientConfig>) -> Result<Self, WireErr> {
        let DbStream::Plain(tcp) = self.stream else {
            return Err(WireErr::new(TestStep::Ssl, Code::DatabaseTLSFailed));
        };
        let (tls_stream, _) = upgrade_tls_stream(tcp, host, tls_cfg).await?;
        Ok(Self { stream: tls_stream, seq: self.seq })
    }

    /// Reads one MySQL packet. Rejects split packets (`0xFFFFFF`), payloads over
    /// [`MAX_MYSQL_PACKET_BYTES`] (checked before allocating), and mismatched sequence IDs.
    pub(crate) async fn read_packet(&mut self, step: TestStep) -> Result<Vec<u8>, WireErr> {
        self.read_packet_tagged(step).await.map_err(ListErr::into_wire)
    }

    /// Reads the first packet of a query, reporting an I/O failure on the 4-byte header as
    /// [`ListErr::BeforeReply`] so a dead reused connection can be retried once.
    pub(crate) async fn read_packet_tagged(&mut self, step: TestStep) -> Result<Vec<u8>, ListErr> {
        let mut header = [0u8; 4];
        self.stream.read_exact(&mut header).await.map_err(|_| ListErr::BeforeReply(WireErr::new(step, Code::DatabaseUnreachable)))?;
        let len = (header[0] as usize) | ((header[1] as usize) << 8) | ((header[2] as usize) << 16);
        let seq = header[3];
        if len == SPLIT_PACKET_LEN || len > MAX_MYSQL_PACKET_BYTES {
            return Err(ListErr::AfterReply(WireErr::new(step, Code::DatabaseUnreachable)));
        }
        if seq != self.seq {
            return Err(ListErr::AfterReply(WireErr::new(step, Code::DatabaseUnreachable)));
        }
        self.seq = self.seq.wrapping_add(1);
        let mut payload = vec![0u8; len];
        if len > 0 {
            self.stream.read_exact(&mut payload).await.map_err(|_| ListErr::AfterReply(WireErr::new(step, Code::DatabaseUnreachable)))?;
        }
        Ok(payload)
    }

    /// Writes one MySQL packet using `self.seq`, flushes, and increments `self.seq`.
    pub(crate) async fn write_packet(&mut self, payload: &[u8], step: TestStep) -> Result<(), WireErr> {
        let len = payload.len();
        if len >= SPLIT_PACKET_LEN {
            return Err(WireErr::new(step, Code::DatabaseUnreachable));
        }
        let mut buf = Zeroizing::new(Vec::with_capacity(4 + len));
        buf.push((len & 0xFF) as u8);
        buf.push(((len >> 8) & 0xFF) as u8);
        buf.push(((len >> 16) & 0xFF) as u8);
        buf.push(self.seq);
        buf.extend_from_slice(payload);
        self.stream.write_all_flush(&buf).await.map_err(|_| WireErr::new(step, Code::DatabaseUnreachable))?;
        self.seq = self.seq.wrapping_add(1);
        Ok(())
    }
}

/// Classifies a MySQL ERR packet (`0xFF`) into a step, stable code, and scrubbed server message.
pub(crate) fn classify_err_packet(payload: &[u8], default_step: TestStep, password: &[u8]) -> WireErr {
    if payload.len() < 3 || payload[0] != 0xFF {
        return WireErr::new(default_step, Code::DatabaseUnreachable);
    }
    let errno = u16::from_le_bytes([payload[1], payload[2]]);
    let msg_bytes = match payload.get(3..) {
        Some(rest) if rest.first() == Some(&b'#') && rest.len() >= 6 => &rest[6..],
        Some(rest) => rest,
        None => &[],
    };
    let scrubbed = scrub(&String::from_utf8_lossy(msg_bytes), password);
    let connecting = default_step != TestStep::Query;
    match errno {
        ERR_UNKNOWN_DB => {
            let step = if connecting { TestStep::Database } else { TestStep::Query };
            WireErr::with_server_message(step, Code::DatabaseDBNotFound, scrubbed)
        }
        ERR_ACCESS_DENIED_DB | ERR_ACCESS_DENIED | ERR_HOST_NOT_ALLOWED => {
            let step = if connecting { TestStep::Auth } else { TestStep::Query };
            WireErr::with_server_message(step, Code::DatabaseAuthFailed, scrubbed)
        }
        _ => WireErr::with_server_message(default_step, Code::DatabaseUnreachable, scrubbed),
    }
}
