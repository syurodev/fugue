//! Linear, zero-regex masking for URL credentials (`://userinfo@`) and `password=` / `passwd=` /
//! `pwd=` / `pgpassword=` / `mysql_pwd=` / `sslpassword=` query or key=value pairs.
//!
//! Known and accepted for URL userinfo: an unencoded `/` inside a user or token, and a password
//! consisting solely of ASCII digits followed by `/`, stay unmasked.

fn is_url_span_end(b: u8) -> bool {
    b.is_ascii_whitespace() || b.is_ascii_control()
}

fn find_userinfo_delim(span: &[u8]) -> Option<usize> {
    for (k, &b) in span.iter().enumerate() {
        if matches!(b, b'/' | b'?' | b'#' | b'"') {
            return Some(k);
        }
        if b == b'\'' {
            let between_alnum = k > 0 && k + 1 < span.len() && span[k - 1].is_ascii_alphanumeric() && span[k + 1].is_ascii_alphanumeric();
            if !between_alnum {
                return Some(k);
            }
        }
    }
    None
}

/// Returns the relative offset of `@` in `span` to mask up to, or `None` to leave `span` intact.
fn url_userinfo_at(span: &[u8]) -> Option<usize> {
    let d = find_userinfo_delim(span);
    let head = match d {
        Some(d_pos) => &span[..d_pos],
        None => span,
    };
    if let Some(at_pos) = head.iter().rposition(|&b| b == b'@') {
        return (at_pos > 0).then_some(at_pos);
    }
    let d_pos = d?;
    let colon_search_start = if head.starts_with(b"[") { head.iter().position(|&b| b == b']').map(|p| p + 1)? } else { 0 };
    let colon_rel = head[colon_search_start..].iter().position(|&b| b == b':')?;
    let between = &head[colon_search_start + colon_rel + 1..d_pos];
    let all_digits = !between.is_empty() && between.iter().all(u8::is_ascii_digit);
    if all_digits {
        return None;
    }
    span.iter().rposition(|&b| b == b'@').filter(|&p| p > 0)
}

/// Replaces `://userinfo@` linearly according to `url_userinfo_at`, leaving ordinary URL paths,
/// queries, fragments, ports, and adjacent JSON emails intact.
pub(super) fn mask_url_credentials(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut last = 0usize;
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"://" {
            let start = i + 3;
            let mut j = start;
            while j < bytes.len() && !is_url_span_end(bytes[j]) {
                if j > start && j + 3 <= bytes.len() && &bytes[j..j + 3] == b"://" {
                    break;
                }
                j += 1;
            }
            if let Some(at_rel) = url_userinfo_at(&bytes[start..j]) {
                let at_pos = start + at_rel;
                if out.is_empty() {
                    out.reserve(text.len());
                }
                out.push_str(&text[last..start]);
                out.push_str("[secret:url-credentials]@");
                last = at_pos + 1;
                i = at_pos + 1;
                continue;
            }
            i = j;
            continue;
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
    for key in [
        b"password".as_slice(),
        b"passwd".as_slice(),
        b"pwd".as_slice(),
        b"pgpassword".as_slice(),
        b"mysql_pwd".as_slice(),
        b"sslpassword".as_slice(),
    ] {
        if bytes.get(i..i + key.len()).is_some_and(|s| s.eq_ignore_ascii_case(key)) {
            return Some(i + key.len());
        }
    }
    None
}

fn is_empty_after(bytes: &[u8], pos: usize) -> bool {
    bytes.get(pos).is_none_or(|&b| is_url_span_end(b) || matches!(b, b')' | b',' | b';' | b'&' | b':'))
}

fn advance_qmark(bytes: &[u8], from: usize, to: usize, seen_qmark: &mut bool) {
    for &b in &bytes[from..to] {
        if is_url_span_end(b) {
            *seen_qmark = false;
        } else if b == b'?' {
            *seen_qmark = true;
        }
    }
}

fn scan_doubled_single(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
        } else if bytes.get(i..i + 2) == Some(b"''") {
            return i + 2;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn scan_escaped_double(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if bytes.get(i..i + 2) == Some(b"\\\\") || bytes.get(i..i + 2) == Some(b"\\\"") {
            if bytes.get(i..i + 2) == Some(b"\\\"") {
                return i + 2;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    bytes.len()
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

fn scan_unquoted_value(bytes: &[u8], start: usize, url_query: bool) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if is_url_span_end(b) || (url_query && matches!(b, b'&' | b'#' | b'"')) {
            break;
        }
        i += 1;
    }
    i
}

enum PwVal {
    Empty(usize),
    Masked(usize),
}

fn scan_pw_value(bytes: &[u8], val_start: usize, url_query: bool) -> PwVal {
    if bytes.get(val_start..val_start + 3) == Some(b"'''") {
        return PwVal::Masked(scan_quoted_value(bytes, b'\'', val_start + 1));
    }
    if bytes.get(val_start..val_start + 2) == Some(b"''") {
        return if is_empty_after(bytes, val_start + 2) {
            PwVal::Empty(val_start + 2)
        } else {
            PwVal::Masked(scan_doubled_single(bytes, val_start + 2))
        };
    }
    if bytes.get(val_start..val_start + 4) == Some(br#"\"\""#) && is_empty_after(bytes, val_start + 4) {
        return PwVal::Empty(val_start + 4);
    }
    if bytes.get(val_start..val_start + 2) == Some(br#"\""#) {
        return PwVal::Masked(scan_escaped_double(bytes, val_start + 2));
    }
    match bytes.get(val_start).copied() {
        Some(q @ (b'\'' | b'"')) => PwVal::Masked(scan_quoted_value(bytes, q, val_start + 1)),
        Some(_) => PwVal::Masked(scan_unquoted_value(bytes, val_start, url_query)),
        None => PwVal::Empty(val_start),
    }
}

/// Masks values assigned to `password=`, `passwd=`, `pwd=`, `pgpassword=`, `mysql_pwd=`, or
/// `sslpassword=` (case-insensitive) in a single linear pass: URL queries stop unquoted values at
/// `&`/`#`/`"`/whitespace; key=value strings stop at whitespace only; empty `''` / `\"\"` stay
/// unchanged.
pub(super) fn mask_password_kv(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut last = 0usize;
    let mut i = 0usize;
    let mut seen_qmark = false;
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
                match scan_pw_value(bytes, val_start, seen_qmark) {
                    PwVal::Empty(end) => {
                        advance_qmark(bytes, i, end, &mut seen_qmark);
                        i = end;
                        continue;
                    }
                    PwVal::Masked(val_end) if val_end > val_start && &text[val_start..val_end] != "[secret:password]" => {
                        if out.is_empty() {
                            out.reserve(text.len());
                        }
                        out.push_str(&text[last..val_start]);
                        out.push_str("[secret:password]");
                        advance_qmark(bytes, i, val_end, &mut seen_qmark);
                        last = val_end;
                        i = val_end;
                        continue;
                    }
                    PwVal::Masked(_) => {}
                }
            }
        }
        advance_qmark(bytes, i, i + 1, &mut seen_qmark);
        i += 1;
    }
    if out.is_empty() {
        return text.to_owned();
    }
    out.push_str(&text[last..]);
    out
}
