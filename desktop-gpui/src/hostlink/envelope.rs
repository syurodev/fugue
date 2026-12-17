//! Connect streaming envelopes: one flags byte, a four byte big-endian length, then the payload
//! (`desktop/src/shared/envelope.ts`).

use bytes::{Buf, Bytes, BytesMut};

/// Set on the last envelope of a stream; its payload is JSON (error and metadata).
pub const FLAG_END_STREAM: u8 = 0x02;
/// Set when the payload is compressed. The client asks for identity encoding, so it is never expected.
pub const FLAG_COMPRESSED: u8 = 0x01;
const HEADER_BYTES: usize = 5;
/// The most one message may hold, for a unary answer and for one stream envelope alike. Pages are far
/// smaller; this keeps a corrupt length prefix or a misbehaving host from costing gigabytes.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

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
        if len > MAX_MESSAGE_BYTES {
            return Err(EnvelopeTooLarge);
        }
        if self.buf.len() < HEADER_BYTES + len {
            return Ok(None);
        }
        self.buf.advance(HEADER_BYTES);
        Ok(Some(Envelope { flags, data: self.buf.split_to(len).freeze() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_oversize_length_is_refused_from_the_header_alone() {
        let mut reader = EnvelopeReader::default();
        let too_big = u32::try_from(MAX_MESSAGE_BYTES + 1).unwrap().to_be_bytes();
        reader.push(&[0, too_big[0], too_big[1], too_big[2], too_big[3]]);
        assert!(matches!(reader.next(), Err(EnvelopeTooLarge)));
    }

    #[test]
    fn an_envelope_split_across_chunks_is_whole_once_complete() {
        let wire = frame(0, b"hello").unwrap();
        let mut reader = EnvelopeReader::default();
        for chunk in wire.chunks(2) {
            assert!(reader.next().unwrap().is_none());
            reader.push(chunk);
        }
        let envelope = reader.next().unwrap().unwrap();
        assert_eq!((envelope.flags, &envelope.data[..]), (0, &b"hello"[..]));
        assert!(reader.next().unwrap().is_none());
    }

    #[test]
    fn two_envelopes_in_one_chunk_come_out_in_order() {
        let mut reader = EnvelopeReader::default();
        reader.push(&[frame(0, b"a").unwrap(), frame(FLAG_END_STREAM, b"{}").unwrap()].concat());
        assert_eq!(&reader.next().unwrap().unwrap().data[..], b"a");
        assert_eq!(reader.next().unwrap().unwrap().flags, FLAG_END_STREAM);
    }

    #[test]
    fn the_flags_survive_framing() {
        let mut reader = EnvelopeReader::default();
        reader.push(&frame(FLAG_COMPRESSED, b"x").unwrap());
        assert_eq!(reader.next().unwrap().unwrap().flags & FLAG_COMPRESSED, FLAG_COMPRESSED);
    }
}
