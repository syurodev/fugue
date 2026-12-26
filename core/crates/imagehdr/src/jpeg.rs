//! The JPEG frame header: the first baseline, extended or progressive start of frame.

pub(crate) fn size(raw: &[u8]) -> Option<(u32, u32)> {
    let mut rest = raw.get(2..)?;
    let mut seen = None;
    let mut jfif = false;
    loop {
        // A marker is 0xff, any number of 0xff fill bytes, and its code. Stray bytes before it are
        // skipped, as the Go decoder skips them.
        let start = rest.iter().position(|&b| b == 0xff)?;
        rest = rest.get(start..)?;
        let code_at = rest.iter().position(|&b| b != 0xff)?;
        let code = *rest.get(code_at)?;
        rest = rest.get(code_at + 1..)?;
        match code {
            // A stuffed zero and the restart markers carry no length.
            0x00 | 0xd0..=0xd7 => continue,
            // The end of the image before its pixels.
            0xd9 => return None,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes(rest.get(..2)?.try_into().ok()?));
        let segment = rest.get(2..length)?;
        rest = rest.get(length..)?;
        match code {
            0xc0..=0xc2 => {
                if seen.is_some() {
                    return None;
                }
                seen = Some(frame(segment)?);
                // Go stops at the frame of a JFIF file and otherwise reads on to the pixels.
                if jfif {
                    return seen;
                }
            }
            0xda => return seen,
            0xe0 if segment.len() >= 5 => jfif = segment.starts_with(b"JFIF\0"),
            // Application and comment segments, tables and the restart interval.
            0xc4 | 0xdb | 0xdd | 0xe0..=0xef | 0xfe => {}
            // Lossless, hierarchical and arithmetic frames, and unknown markers.
            _ => return None,
        }
    }
}

fn frame(segment: &[u8]) -> Option<(u32, u32)> {
    let [precision, h0, h1, w0, w1, count, components @ ..] = segment else { return None };
    if *precision != 8 || !matches!(count, 1 | 3 | 4) || components.len() != usize::from(*count) * 3 {
        return None;
    }
    let components = components.as_chunks::<3>().0;
    for (at, &[id, sampling, table]) in components.iter().enumerate() {
        let (horizontal, vertical) = (sampling >> 4, sampling & 0x0f);
        let repeated = components.iter().take(at).any(|other| other[0] == id);
        if repeated || table > 3 || !matches!(horizontal, 1 | 2 | 4) || !matches!(vertical, 1 | 2 | 4) {
            return None;
        }
        if *count == 4 {
            // Only the two layouts in use: the first and last channel full, the others quarters.
            let first = components.first()?[1];
            let fits = match at {
                0 => matches!(sampling, 0x11 | 0x22),
                1 | 2 => sampling == 0x11,
                _ => sampling == first,
            };
            if !fits {
                return None;
            }
        }
    }
    Some((u32::from(u16::from_be_bytes([*w0, *w1])), u32::from(u16::from_be_bytes([*h0, *h1]))))
}
