//! JSON bytes as Go's `json.Marshal` writes them, for the payloads both hosts send: compact, with
//! `<`, `>`, `&`, U+2028 and U+2029 escaped.
//!
//! Callers: the workspace and app state services.

/// Compacts the valid JSON `raw` and escapes what Go escapes, as `json.Marshal` does to a
/// `RawMessage`. Everything else is kept byte for byte.
pub(crate) fn compact(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let (mut quoted, mut escaped) = (false, false);
    let mut at = 0;
    while let Some(&byte) = raw.get(at) {
        at += 1;
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' if !quoted => continue,
            b'<' => out.extend_from_slice(br"\u003c"),
            b'>' => out.extend_from_slice(br"\u003e"),
            b'&' => out.extend_from_slice(br"\u0026"),
            0xE2 if raw.get(at) == Some(&0x80) && matches!(raw.get(at + 1), Some(0xA8 | 0xA9)) => {
                out.extend_from_slice(if raw.get(at + 1) == Some(&0xA8) { br"\u2028" } else { br"\u2029" });
                at += 2;
            }
            byte => {
                out.push(byte);
                if byte == b'"' && !escaped {
                    quoted = !quoted;
                }
            }
        }
        escaped = quoted && byte == b'\\' && !escaped;
    }
    out
}

/// `value` as Go's `json.Marshal` writes it. The fields keep the order of the type.
pub(crate) fn marshal(value: &impl serde::Serialize) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(value).map(|raw| compact(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_goes_and_what_go_escapes_is_escaped() {
        let raw = "{ \"a b\" :\t[1, \"<&> \\\" \\\\\" , \"\u{2028}\u{2029}é\" ] }\n";
        let want = "{\"a b\":[1,\"\\u003c\\u0026\\u003e \\\" \\\\\",\"\\u2028\\u2029é\"]}";
        assert_eq!(String::from_utf8(compact(raw.as_bytes())).unwrap(), want);
    }

    #[test]
    fn a_quote_after_an_escaped_backslash_ends_the_string() {
        assert_eq!(compact(br#"["\\", 2]"#), br#"["\\",2]"#);
    }
}
