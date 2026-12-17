//! Connect streaming envelopes: one flags byte, a four byte big-endian length, then the payload
//! (`desktop/src/shared/envelope.ts`).

use bytes::{Buf, Bytes, BytesMut};

/// Set on the last envelope of a stream; its payload is JSON (error and metadata).
pub const FLAG_END_STREAM: u8 = 0x02;
/// Set when the payload is compressed. The client asks for identity encoding, so it is never expected.
pub const FLAG_COMPRESSED: u8 = 0x01;
const HEADER_BYTES: usize = 5;
/// Keeps a corrupt length prefix from allocating gigabytes; the host caps what it sends far lower.
const MAX_ENVELOPE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct EnvelopeTooLarge;

pub fn frame(flags: u8, payload: &[u8]) -> Result<Bytes, EnvelopeTooLarge> {
    let len = u32::try_from(payload.len()).map_err(|_| EnvelopeTooLarge)?;
    let mut out = BytesMut::with_capacity(HEADER_BYTES + payload.len());
    out.extend_from_slice(&[flags]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out.freeze())
}

pub struct Envelope {
    pub flags: u8,
    pub data: Bytes,
}

/// Incremental envelope parser: feed chunks as they arrive, take whole envelopes out.
#[derive(Default)]
pub struct EnvelopeReader {
    buf: BytesMut,
}

impl EnvelopeReader {
    pub fn push(&mut self, chunk: &[u8]) {
        self.buf.extend_from_slice(chunk);
    }

    /// The next whole envelope, `None` while one is still incomplete.
    pub fn next(&mut self) -> Result<Option<Envelope>, EnvelopeTooLarge> {
        let Some(header) = self.buf.get(..HEADER_BYTES) else { return Ok(None) };
        let flags = header[0];
        let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
        if len > MAX_ENVELOPE_BYTES {
            return Err(EnvelopeTooLarge);
        }
        if self.buf.len() < HEADER_BYTES + len {
            return Ok(None);
        }
        self.buf.advance(HEADER_BYTES);
        Ok(Some(Envelope { flags, data: self.buf.split_to(len).freeze() }))
    }
}
