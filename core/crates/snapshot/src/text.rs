//! Bytes as the Go host shows them: each byte that is not UTF-8 becomes one replacement character.

/// `raw` as text, one U+FFFD for every byte that is not part of a character.
pub(crate) fn go_lossy(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        out.push_str(chunk.valid());
        out.extend(std::iter::repeat_n('\u{fffd}', chunk.invalid().len()));
    }
    out
}
