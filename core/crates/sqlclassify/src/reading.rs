//! Purpose: the ways a server could be set to read the quotes of a text, and whether they agree.
//! Owner: Database module (FUG-672).
//! Callers: `split`, the denylist and the redaction of this crate.

use crate::lex::{is_space, scan_with, RawStmt, Token, TokenKind};
use crate::Dialect;

/// One reading of the ambiguous parts of a dialect: whether a backslash escapes in every
/// single-quoted string (PostgreSQL with `standard_conforming_strings` off; MySQL unless
/// `NO_BACKSLASH_ESCAPES`), whether a double quote opens a name (MySQL `ANSI_QUOTES`), and whether
/// the reader has the two rules not every one has: PostgreSQL keeps the escapes of an `E'...'`
/// string in its continuation, and MariaDB ends `\N` at the `N`.
#[derive(Clone, Copy)]
pub(crate) struct Variant {
    pub backslash: bool,
    pub dq_ident: bool,
    pub server_rules: bool,
}

/// The readings a server could make; the first is the default of the dialect. Those without the
/// server's own rules are the ones of the Go host: nothing it sees is lost here.
fn variants(d: Dialect) -> &'static [Variant] {
    const fn v(backslash: bool, dq_ident: bool, server_rules: bool) -> Variant {
        Variant { backslash, dq_ident, server_rules }
    }
    match d {
        Dialect::MySql => {
            const {
                &[
                    v(true, false, true),
                    v(false, false, true),
                    v(true, true, true),
                    v(false, true, true),
                    v(true, false, false),
                    v(false, false, false),
                    v(true, true, false),
                    v(false, true, false),
                ]
            }
        }
        // With a backslash escaping everywhere a continued string needs no rule.
        Dialect::Postgres => const { &[v(false, false, true), v(true, false, true), v(false, false, false)] },
    }
}

/// Every reading of `src` the server could be set to make, the dialect's default first.
pub(crate) fn readings(src: &[u8], d: Dialect) -> impl Iterator<Item = Vec<RawStmt>> + '_ {
    // Without a backslash, or a double quote, the readings that differ in it are one.
    let (slash, double) = (src.contains(&b'\\'), src.contains(&b'"'));
    let escapes = d == Dialect::MySql;
    let told_apart = move |v: &&Variant| (slash || (v.backslash == escapes && v.server_rules)) && (double || !v.dq_ident);
    variants(d).iter().filter(told_apart).map(move |v| scan_with(src, d, *v))
}

/// Tokenizes `src`. What cannot be read leaves the statement flagged, never silently shorter.
/// The text is read once for every reading the server could be set to; when they disagree on
/// where a statement, a word or a quoted string or name begins or ends, every statement is
/// flagged.
pub(crate) fn scan(src: &[u8], d: Dialect) -> Vec<RawStmt> {
    let mut all = readings(src, d);
    let Some(mut first) = all.next() else { return Vec::new() };
    if all.any(|other| !same_scan(&first, &other)) {
        first.iter_mut().for_each(|s| s.bad = true);
    }
    first
}

/// Whether two readings found the same statements made of the same tokens at the same places.
/// Only what a double-quoted item is, a string or a name, may differ.
fn same_scan(a: &[RawStmt], b: &[RawStmt]) -> bool {
    fn shape(t: &Token) -> (TokenKind, u32, usize, usize) {
        let kind = if t.kind == TokenKind::Str { TokenKind::Other } else { t.kind };
        (kind, t.depth, t.from, t.to)
    }
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.end == b.end && a.exec == b.exec && a.bad == b.bad && a.toks.iter().map(shape).eq(b.toks.iter().map(shape)))
}

/// Whether PostgreSQL reads the string after `gap` as more of the one before it: white space
/// and `--` comments only, with a line break among them.
pub(crate) fn continues(gap: &[u8]) -> bool {
    let (mut rest, mut broke) = (gap, false);
    while let Some((&c, after)) = rest.split_first() {
        rest = after;
        if c == b'-' && after.first() == Some(&b'-') {
            let end = after.iter().position(|&c| c == b'\n' || c == b'\r').unwrap_or(after.len());
            rest = after.get(end..).unwrap_or_default();
        } else if !is_space(c) {
            return false;
        }
        broke |= c == b'\n' || c == b'\r';
    }
    broke
}
