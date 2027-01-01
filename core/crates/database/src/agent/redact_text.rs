//! Linear, zero-regex masking for URL credentials (`://userinfo@` with or without a colon,
//! up to the last `@` in the token) and `password=` / `passwd=` / `pwd=` query or key=value pairs.

fn is_url_span_end(b: u8) -> bool {
    b.is_ascii_whitespace() || b.is_ascii_control()
}

/// Replaces `://userinfo@` (with or without `:`, allowing `/`, quotes, and extra `@` in the
/// password) up to the last `@` in the non-whitespace span after `://`.
pub(super) fn mask_url_credentials(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut last = 0usize;
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"://" {
            let start = i + 3;
            let mut j = start;
            let mut last_at = None;
            while j < bytes.len() && !is_url_span_end(bytes[j]) {
                // Stop before a second `://` in the same span so unrelated URLs stay separate.
                if j > start && j + 3 <= bytes.len() && &bytes[j..j + 3] == b"://" {
                    break;
                }
                if bytes[j] == b'@' {
                    last_at = Some(j);
                }
                j += 1;
            }
            if let Some(at_pos) = last_at {
                if at_pos > start {
                    if out.is_empty() {
                        out.reserve(text.len());
                    }
                    out.push_str(&text[last..start]);
                    out.push_str("[secret:url-credentials]@");
                    last = at_pos + 1;
                    i = at_pos + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    if out.is_empty() {
        return text.to_owned();
    }
    out.push_str(&text[last..]);
    out
}

fn match_pw_key(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    for key in [b"password".as_slice(), b"passwd".as_slice(), b"pwd".as_slice()] {
        if bytes.get(i..i + key.len()).is_some_and(|s| s.eq_ignore_ascii_case(key)) {
            return Some(i + key.len());
        }
    }
    None
}

fn scan_quoted_value(bytes: &[u8], quote: u8, start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if (bytes[i] == b'\\' && i + 1 < bytes.len()) || (bytes[i] == quote && bytes.get(i + 1) == Some(&quote)) {
            i += 2;
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn scan_unquoted_value(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b.is_ascii_control() || matches!(b, b'&' | b';' | b')' | b',' | b'\'' | b'"') {
            break;
        }
        i += 1;
    }
    i
}

/// Masks values assigned to `password=`, `passwd=`, or `pwd=` (case-insensitive) in URL query
/// strings and `key=value` strings (quoted or unquoted).
pub(super) fn mask_password_kv(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(after_key) = match_pw_key(bytes, i) {
            let mut j = after_key;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if bytes.get(j) == Some(&b'=') {
                j += 1;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                let val_start = j;
                let (val_end, skip_after) = match bytes.get(val_start).copied() {
                    Some(q @ (b'\'' | b'"')) => {
                        let end = scan_quoted_value(bytes, q, val_start + 1);
                        (end, end)
                    }
                    Some(_) => {
                        let end = scan_unquoted_value(bytes, val_start);
                        (end, end)
                    }
                    None => (val_start, val_start),
                };
                if val_end > val_start && &text[val_start..val_end] != "[secret:password]" {
                    if out.is_empty() {
                        out.reserve(text.len());
                    }
                    out.push_str(&text[last..val_start]);
                    out.push_str("[secret:password]");
                    last = val_end;
                    i = skip_after;
                    continue;
                }
            }
        }
        i += 1;
    }
    if out.is_empty() {
        return text.to_owned();
    }
    out.push_str(&text[last..]);
    out
}
