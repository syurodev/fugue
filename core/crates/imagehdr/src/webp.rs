//! The canvas size from the first chunk of a WebP: `VP8 ` (lossy), `VP8L` (lossless) or `VP8X`
//! (extended).

pub(crate) fn size(raw: &[u8]) -> Option<(u32, u32)> {
    let data = raw.get(20..)?;
    match raw.get(12..16)? {
        b"VP8 " => lossy(data),
        b"VP8L" => lossless(data),
        b"VP8X" => extended(data),
        _ => None,
    }
}

/// The 14-bit sizes after the frame tag and start code.
fn lossy(data: &[u8]) -> Option<(u32, u32)> {
    let [_, _, _, 0x9d, 0x01, 0x2a, w0, w1, h0, h1, ..] = *data else { return None };
    Some((u32::from(u16::from_le_bytes([w0, w1]) & 0x3fff), u32::from(u16::from_le_bytes([h0, h1]) & 0x3fff)))
}

/// Two 14-bit "size minus one" fields after the signature byte.
fn lossless(data: &[u8]) -> Option<(u32, u32)> {
    let [0x2f, a, b, c, d, ..] = *data else { return None };
    let bits = u32::from_le_bytes([a, b, c, d]);
    Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
}

/// Two 24-bit "canvas size minus one" fields after the flags.
fn extended(data: &[u8]) -> Option<(u32, u32)> {
    let [_, _, _, _, w0, w1, w2, h0, h1, h2, ..] = *data else { return None };
    Some((u32::from_le_bytes([w0, w1, w2, 0]) + 1, u32::from_le_bytes([h0, h1, h2, 0]) + 1))
}
