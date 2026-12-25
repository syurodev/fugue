//! The PNG header: `IHDR`, and for a paletted image its `PLTE`, each with its checksum.

/// A chunk's type and data, when the whole chunk is there and its checksum holds.
fn chunk<'a>(rest: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let length = usize::try_from(u32::from_be_bytes(rest.get(..4)?.try_into().ok()?)).ok()?;
    let end = length.checked_add(8)?;
    let body = rest.get(4..end)?;
    let sum = u32::from_be_bytes(rest.get(end..end.checked_add(4)?)?.try_into().ok()?);
    if crc32(body) != sum {
        return None;
    }
    *rest = rest.get(end + 4..)?;
    Some((body.get(..4)?, body.get(4..)?))
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes
        .iter()
        .fold(u32::MAX, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), |crc, _| (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())))
}

pub(crate) fn size(raw: &[u8]) -> Option<(u32, u32)> {
    let mut rest = raw.get(8..)?;
    let (kind, header) = chunk(&mut rest)?;
    let [w0, w1, w2, w3, h0, h1, h2, h3, depth, colour, compression, filter, interlace] = *<&[u8; 13]>::try_from(header).ok()?;
    let allowed: &[u8] = match colour {
        0 => &[1, 2, 4, 8, 16],
        2 | 4 | 6 => &[8, 16],
        3 => &[1, 2, 4, 8],
        _ => return None,
    };
    if kind != b"IHDR" || compression != 0 || filter != 0 || interlace > 1 || !allowed.contains(&depth) {
        return None;
    }
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    if i32::try_from(width).is_err() || i32::try_from(height).is_err() {
        return None;
    }
    if colour == 3 {
        palette(&mut rest, depth)?;
    }
    Some((width, height))
}

/// A paletted header is read up to the transparency chunk or the start of the pixels, and the
/// palette comes before both.
fn palette(rest: &mut &[u8], depth: u8) -> Option<()> {
    let mut seen = false;
    loop {
        // Only the length and type of the pixel data are read.
        if rest.get(4..8)? == b"IDAT" {
            return seen.then_some(());
        }
        let (kind, data) = chunk(rest)?;
        match kind {
            b"PLTE" => {
                let entries = data.len() / 3;
                if seen || data.len() % 3 != 0 || entries == 0 || entries > 1 << depth {
                    return None;
                }
                seen = true;
            }
            b"tRNS" => return (seen && data.len() <= 256).then_some(()),
            b"IEND" | b"IHDR" => return None,
            _ => {}
        }
    }
}
