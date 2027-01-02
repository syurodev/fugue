//! Purpose: what a statement that speaks of a password may keep: none of its literals, and nothing
//! at all where the password may stand in another form than a literal.
//! Owner: Database module (FUG-672).
//! Callers: the redaction of this crate.
//!
//! No attempt is made to find which literal is the password. A statement speaks of one when a
//! password word stands anywhere in it, and then every literal goes. It is withheld whole when a
//! word stands inside a literal, or where a password word or `IDENTIFIED` takes a value and what
//! follows is not plainly something else: a literal, a placeholder, a qualified name, a call or a
//! keyword of the list.

use crate::lex::{Token, TokenKind};
use crate::name::{literal_content, quoted_name, skip_uescape, upper};

/// The words a password goes by. A statement also speaks of one with `IDENTIFIED`.
const NAMES: [&str; 4] = ["PASSWORD", "PASSWD", "PWD", "PASSFILE"];

/// What may stand between a password word and its value.
const CONNECTORS: &[&str] = &["TO", "IS", "NOT", "LIKE", "ILIKE", "RLIKE", "REGEXP", "IN", "BETWEEN", "GLOB", "SIMILAR", "DISTINCT"];

/// What may stand between `IDENTIFIED` and the value, besides those.
const IDENTIFYING: &[&str] = &["BY", "AS", "USING", "WITH"];

/// The keywords that may stand where a value would without being one.
const KEYWORDS: &[&str] = &[
    "ACCOUNT",
    "AND",
    "AS",
    "ASC",
    "BINARY",
    "BLOB",
    "BY",
    "BYTEA",
    "CASCADE",
    "CASE",
    "CHAR",
    "CHARACTER",
    "COLLATE",
    "CROSS",
    "DAY",
    "DEFAULT",
    "DESC",
    "ELSE",
    "END",
    "EXCEPT",
    "EXPIRE",
    "FALSE",
    "FIRST",
    "FROM",
    "FULL",
    "GROUP",
    "HAVING",
    "HISTORY",
    "IDENTIFIED",
    "INNER",
    "INTERSECT",
    "INTERVAL",
    "INTO",
    "JOIN",
    "LAST",
    "LEFT",
    "LIMIT",
    "LOCK",
    "NEVER",
    "NULL",
    "NULLS",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "PASSWORD",
    "RANDOM",
    "REPLACE",
    "REQUIRE",
    "RESTRICT",
    "RETURNING",
    "REUSE",
    "RIGHT",
    "SELECT",
    "SET",
    "TEXT",
    "THEN",
    "TRUE",
    "UNION",
    "UNKNOWN",
    "UNLOCK",
    "USING",
    "VALID",
    "VALIDATE",
    "VALUES",
    "VARBINARY",
    "VARCHAR",
    "VERIFY",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

/// Whether a password word stands anywhere in the text, in a name, a literal or a comment.
pub(crate) fn mentions_password(text: &[u8]) -> bool {
    speaks(&upper(text))
}

fn speaks(upper: &str) -> bool {
    upper.contains("IDENTIFIED") || NAMES.iter().any(|w| upper.contains(w))
}

/// The tokens of one statement. Every question is answered in one pass over them.
pub(crate) struct Statement<'a> {
    pub src: &'a [u8],
    pub toks: &'a [Token],
}

impl Statement<'_> {
    /// The upper-case name at `i`: a bare word, or a quoted one with its escapes read.
    fn name(&self, i: usize) -> Option<String> {
        let t = self.toks.get(i)?;
        match t.kind {
            TokenKind::Word => Some(upper(t.text(self.src))),
            // MySQL takes `"..."` for a string, or with `ANSI_QUOTES` for a name.
            TokenKind::Other | TokenKind::Str => quoted_name(self.src, self.toks, i),
            _ => None,
        }
    }

    /// Whether some name, as the server would read it, holds a password word.
    pub(crate) fn names_a_password(&self) -> bool {
        (0..self.toks.len()).any(|i| self.name(i).is_some_and(|n| speaks(&n)))
    }

    /// Whether masking the literals may not be enough.
    pub(crate) fn may_show_a_value(&self) -> bool {
        let plain = self.values(&[]);
        let identifying = self.values(IDENTIFYING);
        let mut identified = false;
        // Many words of a run may lead to one value: it is judged once, so the pass stays linear.
        let mut judged = None;
        (0..self.toks.len()).any(|i| {
            if self.in_a_literal(i) {
                return true;
            }
            let Some(name) = self.name(i) else { return false };
            if identified && ["BY", "AS", "USING", "REPLACE"].contains(&name.as_str()) && judged != identifying.get(i + 1) {
                judged = identifying.get(i + 1);
                if self.shown(&identifying, i + 1) {
                    return true;
                }
            }
            if name == "IDENTIFIED" {
                identified = true;
                // The name of the plugin is no value.
                let after = if self.word_in(i + 1, &["WITH", "VIA"]) { i + 3 } else { i + 1 };
                return self.shown(&identifying, after);
            }
            if !NAMES.iter().any(|w| name.contains(w)) {
                return false;
            }
            let mut after = skip_uescape(self.src, self.toks, i + 1);
            if self.word_in(after, &["FOR"]) && !self.word_in(after + 1, &["UPDATE", "SHARE", "NO", "KEY"]) {
                // `PASSWORD FOR user = value`.
                let Some(equals) = (after + 1..after + 12).find(|&j| self.punct(j, b'=')) else { return true };
                after = equals;
            } else if self.word_in(after, &["FOR"]) {
                return false;
            }
            self.shown(&plain, after)
        })
    }

    /// For each index, the first token from there on that is not one that leads to a value.
    fn values(&self, more: &[&str]) -> Vec<usize> {
        let leads = |i: usize| {
            let punct = self
                .toks
                .get(i)
                .is_some_and(|t| matches!(t.text(self.src), [b'=' | b':' | b'!' | b'<' | b'>' | b'+' | b'-' | b'~' | b'|']));
            punct || self.toks.get(i).is_some_and(|t| t.kind == TokenKind::Open) || self.word_in(i, CONNECTORS) || self.word_in(i, more)
        };
        let mut values = vec![self.toks.len(); self.toks.len()];
        let mut next = self.toks.len();
        for (i, value) in values.iter_mut().enumerate().rev() {
            if !leads(i) {
                next = i;
            }
            *value = next;
        }
        values
    }

    /// Whether what stands as a value from `from` on may be the password itself.
    fn shown(&self, values: &[usize], from: usize) -> bool {
        let Some(&j) = values.get(from) else { return false };
        let Some(t) = self.toks.get(j) else { return false };
        if self.string_after_prefix(j).is_some() || t.kind == TokenKind::Close {
            return false;
        }
        // A qualified name or a call.
        let goes_on = self.punct(j + 1, b'.') || self.toks.get(j + 1).is_some_and(|n| n.kind == TokenKind::Open);
        match (t.kind, t.text(self.src)) {
            (TokenKind::Word, _) => !goes_on && !self.word_in(j, KEYWORDS),
            (_, b"," | b"." | b";" | b"?" | [b'@', ..] | [b'$', b'0'..=b'9', ..]) => false,
            (_, [b'"' | b'`', _, ..]) => !goes_on,
            _ => true,
        }
    }

    /// Whether the token at `i` is a literal that speaks of a password, or one something is glued
    /// to: neither can be masked with certainty.
    fn in_a_literal(&self, i: usize) -> bool {
        let Some(t) = self.toks.get(i).filter(|t| t.kind == TokenKind::Str) else { return false };
        let glued = self
            .toks
            .get(i + 1)
            .is_some_and(|n| n.from == t.to && (n.kind == TokenKind::Word || n.text(self.src).first().is_some_and(u8::is_ascii_digit)));
        glued || mentions_password(literal_content(self.src, t))
    }

    /// The literals: what each holds, and the bytes it takes with its prefix.
    pub(crate) fn literals(&self) -> impl Iterator<Item = (&[u8], usize, usize)> {
        let toks = self.toks.iter().enumerate().filter(|&(i, _)| self.is_literal(i));
        toks.map(|(i, t)| (literal_content(self.src, t), self.literal_start(i), t.to))
    }

    fn word_in(&self, i: usize, words: &[&str]) -> bool {
        self.toks.get(i).is_some_and(|t| t.word_in(self.src, words))
    }

    fn punct(&self, i: usize, p: u8) -> bool {
        self.toks.get(i).is_some_and(|t| t.is_punct(self.src, p))
    }

    /// Whether `b` exists and starts where `a` ends.
    fn glued(&self, a: usize, b: usize) -> bool {
        matches!((self.toks.get(a), self.toks.get(b)), (Some(a), Some(b)) if a.to == b.from)
    }

    fn is_string(&self, i: usize) -> bool {
        self.toks.get(i).is_some_and(|t| t.kind == TokenKind::Str)
    }

    /// A string, or a `0x...` literal, which MySQL reads as one.
    fn is_literal(&self, i: usize) -> bool {
        let hex = |t: &Token| matches!(t.text(self.src), [b'0', b'x' | b'X', digits @ ..] if !digits.is_empty() && digits.iter().all(u8::is_ascii_hexdigit));
        self.is_string(i) || self.toks.get(i).is_some_and(|t| matches!(t.kind, TokenKind::Other | TokenKind::Num) && hex(t))
    }

    fn is_prefix(&self, i: usize) -> bool {
        self.toks.get(i).is_some_and(|t| {
            t.word_in(self.src, &["E", "N", "B", "X"]) || (t.kind == TokenKind::Word && t.text(self.src).first() == Some(&b'_'))
        })
    }

    /// The literal that starts at `j` or follows a prefix glued to it.
    fn string_after_prefix(&self, j: usize) -> Option<usize> {
        if self.is_literal(j) {
            return Some(j);
        }
        if self.is_prefix(j) && self.glued(j, j + 1) && self.is_string(j + 1) {
            return Some(j + 1);
        }
        let unicode = self.word_in(j, &["U"]) && self.glued(j, j + 1) && self.punct(j + 1, b'&') && self.glued(j + 1, j + 2);
        (unicode && self.is_string(j + 2)).then_some(j + 2)
    }

    /// Where the span of the literal at `i` begins: a prefix glued to the quote belongs to it.
    fn literal_start(&self, i: usize) -> usize {
        let from = |i: usize| self.toks.get(i).map_or(0, |t| t.from);
        let start = from(i);
        let Some(prev) = i.checked_sub(1).filter(|&p| self.glued(p, i)) else { return start };
        if self.is_prefix(prev) {
            return from(prev);
        }
        match prev.checked_sub(1) {
            Some(u) if self.punct(prev, b'&') && self.word_in(u, &["U"]) && self.glued(u, prev) => from(u),
            _ => start,
        }
    }
}
