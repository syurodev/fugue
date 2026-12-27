//! Purpose: the content of quoted names and literals, as the server would read a name.
//! Owner: Database module (FUG-672).
//! Callers: the denylist and the redaction of this crate.
//!
//! Everything here works on bytes: an open quote may end inside a character.

use crate::lex::{Token, TokenKind};
use crate::reading::continues;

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

/// Whether `toks[i]` is the quoted part of a `U&"..."` name.
fn unicode_name(src: &[u8], toks: &[Token], i: usize) -> bool {
    let Some(t) = toks.get(i).filter(|t| t.text(src).first() == Some(&b'"')) else { return false };
    i.checked_sub(2).is_some_and(|u| match (toks.get(u), toks.get(u + 1)) {
        (Some(u), Some(amp)) => amp.to == t.from && amp.text(src) == b"&" && u.is_word(src, "U") && u.to == amp.from,
        _ => false,
    })
}

/// The upper-case name of the quoted identifier at `toks[i]`. A PostgreSQL `U&"..."` name also
/// has its `\XXXX` and `\+XXXXXX` escapes decoded.
pub(crate) fn quoted_name(src: &[u8], toks: &[Token], i: usize) -> Option<String> {
    let text = toks.get(i)?.text(src);
    if unicode_name(src, toks, i) {
        let escape = uescape(src, toks, i + 1).and_then(|clause| clause.escape).unwrap_or(b'\\');
        return unquote_ident(&unescape_unicode(text, escape));
    }
    unquote_ident(text)
}

/// A `UESCAPE` clause: the index after it and, when its literal is one plain character, that
/// character.
struct Uescape {
    first: usize,
    end: usize,
    escape: Option<u8>,
}

/// The `UESCAPE` clause at `toks[j]`. Its literal is any string constant PostgreSQL has: `'!'`,
/// `E'!'`, `$$!$$`, also one continued in several parts.
fn uescape(src: &[u8], toks: &[Token], j: usize) -> Option<Uescape> {
    toks.get(j).filter(|t| t.is_word(src, "UESCAPE"))?;
    let string = |k: usize| toks.get(k).is_some_and(|t| t.kind == TokenKind::Str);
    let prefix = |k: usize| matches!((toks.get(k), toks.get(k + 1)), (Some(a), Some(b)) if a.to == b.from && a.word_in(src, &["E", "N"]));
    let first = if prefix(j + 1) { j + 2 } else { j + 1 };
    if !string(first) {
        return None;
    }
    // A string on the same line is the next item, not more of this one.
    let joined =
        |k: usize| matches!((toks.get(k - 1), toks.get(k)), (Some(a), Some(b)) if continues(src.get(a.to..b.from).unwrap_or_default()));
    let mut end = first + 1;
    while string(end) && joined(end) {
        end += 1;
    }
    let escape = match toks.get(first).map(|t| literal_content(src, t)) {
        Some(&[c]) if end == first + 1 => Some(c),
        _ => None,
    };
    Some(Uescape { first, end, escape })
}

/// Whether `toks[i]` is a `U&"..."` name with an escape character that is not plainly one.
pub(crate) fn unreadable_uescape(src: &[u8], toks: &[Token], i: usize) -> bool {
    unicode_name(src, toks, i) && uescape(src, toks, i + 1).is_some_and(|clause| clause.escape.is_none())
}

/// The index after a `UESCAPE 'c'` clause at `toks[j]`, or `j`.
pub(crate) fn after_uescape(src: &[u8], toks: &[Token], j: usize) -> usize {
    uescape(src, toks, j).map_or(j, |clause| clause.end)
}

/// The index after the first string of a `UESCAPE` clause at `toks[j]`, or `j`: the redaction
/// hides whatever follows it, more parts of the literal included.
pub(crate) fn skip_uescape(src: &[u8], toks: &[Token], j: usize) -> usize {
    uescape(src, toks, j).map_or(j, |clause| clause.first + 1)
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
