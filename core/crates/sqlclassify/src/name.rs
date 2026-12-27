//! Purpose: the content of quoted names and literals, as the server would read a name.
//! Owner: Database module (FUG-672).
//! Callers: the denylist and the redaction of this crate.
//!
//! Everything here works on bytes: an open quote may end inside a character.

use crate::lex::{Token, TokenKind};

/// Upper case by the one-to-one mapping of each character, as Go's `strings.ToUpper` does
/// (so `ſ` is `S` and `ß` stays).
pub(crate) fn upper(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| {
            let mut up = c.to_uppercase();
            match (up.next(), up.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        })
        .collect()
}

/// The name inside `"..."` or `` `...` ``, unquoted and in upper case.
fn unquote_ident(text: &[u8]) -> Option<String> {
    let (&q, rest) = text.split_first()?;
    let (&last, inner) = rest.split_last()?;
    if (q != b'"' && q != b'`') || last != q {
        return None;
    }
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.iter().copied().peekable();
    while let Some(c) = bytes.next() {
        out.push(c);
        if c == q {
            bytes.next_if_eq(&q);
        }
    }
    Some(upper(&out))
}

/// The upper-case name of the quoted identifier at `toks[i]`. A PostgreSQL `U&"..."` name also
/// has its `\XXXX` and `\+XXXXXX` escapes decoded.
pub(crate) fn quoted_name(src: &[u8], toks: &[Token], i: usize) -> Option<String> {
    let t = toks.get(i)?;
    let text = t.text(src);
    let unicode = i.checked_sub(2).is_some_and(|u| match (toks.get(u), toks.get(u + 1)) {
        (Some(u), Some(amp)) => amp.to == t.from && amp.text(src) == b"&" && u.is_word(src, "U") && u.to == amp.from,
        _ => false,
    });
    if unicode && text.len() >= 2 && text.first() == Some(&b'"') {
        return unquote_ident(&unescape_unicode(text, uescape_char(src, toks, i + 1)));
    }
    unquote_ident(text)
}

/// The escape character a `U&"..."` name declares with `UESCAPE 'c'` at `toks[j]`, or a
/// backslash.
fn uescape_char(src: &[u8], toks: &[Token], j: usize) -> u8 {
    if skip_uescape(src, toks, j) != j {
        if let Some(&[c]) = toks.get(j + 1).map(|t| literal_content(src, t)) {
            return c;
        }
    }
    b'\\'
}

/// The index after a `UESCAPE 'c'` clause at `toks[j]`, or `j`.
pub(crate) fn skip_uescape(src: &[u8], toks: &[Token], j: usize) -> usize {
    let clause = toks.get(j).is_some_and(|t| t.is_word(src, "UESCAPE")) && toks.get(j + 1).is_some_and(|t| t.kind == TokenKind::Str);
    if clause {
        j + 2
    } else {
        j
    }
}

/// Decodes the escapes of a `U&"..."` name: `esc` twice is the character itself, `esc` then
/// `XXXX` or `+XXXXXX` is a code point. A malformed escape is left as it is.
fn unescape_unicode(text: &[u8], esc: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while let Some(&c) = text.get(i) {
        i += 1;
        if c != esc {
            out.push(c);
            continue;
        }
        let (mut digits, mut start) = (4, i);
        if text.get(start) == Some(&b'+') {
            (digits, start) = (6, start + 1);
        }
        if text.get(start) == Some(&esc) {
            out.push(esc);
            i = start + 1;
            continue;
        }
        let decoded = text
            .get(start..start + digits)
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        match decoded {
            Some(r) => {
                out.extend_from_slice(r.encode_utf8(&mut [0; 4]).as_bytes());
                i = start + digits;
            }
            None => out.push(esc),
        }
    }
    out
}

/// The bytes inside the quotes of a string token.
pub(crate) fn literal_content<'a>(src: &'a [u8], t: &Token) -> &'a [u8] {
    let text = t.text(src);
    if text.first() == Some(&b'$') {
        // The opening tag runs to the second `$`; the closing one is as long.
        let tag = text.iter().skip(1).position(|&c| c == b'$').map(|p| p + 2);
        return tag.and_then(|n| text.get(n..text.len().checked_sub(n)?)).unwrap_or(text);
    }
    text.get(1..text.len().saturating_sub(1)).unwrap_or(text)
}
