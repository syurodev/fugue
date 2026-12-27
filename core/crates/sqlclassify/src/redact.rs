//! Purpose: replaces the secrets in statements before the query history keeps them
//! (database.mdx DB-16).
//! Owner: Database module (FUG-672).
//! Callers: the query history of the Database service.
//!
//! A string literal is hidden when it follows a password keyword (PASSWORD, ENCRYPTED PASSWORD,
//! IDENTIFIED BY, IDENTIFIED WITH <plugin> BY or AS, SET PASSWORD ... =, PASSWORD(...),
//! OLD_PASSWORD(...), REPLACE in ALTER USER, MASTER_PASSWORD and SOURCE_PASSWORD, OPTIONS
//! entries named password, sslpassword or passfile), when it holds `password=...` or a URL with
//! credentials, or when `is_secret` says so. A statement the tokenizer cannot prove that
//! mentions PASSWORD or IDENTIFIED, or looks like it holds a secret, is replaced whole.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use crate::lex::{scan, Token, TokenKind};
use crate::name::{literal_content, quoted_name, skip_uescape, upper};
use crate::Dialect;

/// What stands for a hidden literal and for a withheld statement.
const LITERAL: &str = "'«redacted»'";
const STATEMENT: &str = "-- statement withheld: it may hold a password";

const PASSWORD_WORDS: &[&str] = &["PASSWORD", "OLD_PASSWORD", "MASTER_PASSWORD", "SOURCE_PASSWORD", "SSLPASSWORD", "PASSFILE"];

/// White space is ASCII's, as in the Go host; the case folding of `(?i)` is Unicode's.
static PASSWORD_ASSIGN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)password[\t\n\x0c\r ]*=[\t\n\x0c\r ]*[^\t\n\x0c\r ]").ok());
static URL_CREDENTIALS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"://[^/\t\n\x0c\r :@]*:[^@\t\n\x0c\r ]+@").ok());

/// `sql` with its secrets hidden: borrowed when nothing was, owned when something was.
pub fn redact<'a>(sql: &'a str, dialect: Dialect, is_secret: &dyn Fn(&str) -> bool) -> Cow<'a, str> {
    let src = sql.as_bytes();
    let mut out = String::new();
    let (mut last, mut changed) = (0, false);
    let mut replace = |from: usize, to: usize, with: &str| {
        out.push_str(sql.get(last..from).unwrap_or_default());
        out.push_str(with);
        (last, changed) = (to.max(last), true);
    };
    for raw in scan(src, dialect) {
        if raw.bad || raw.exec {
            let text = src.get(raw.start..raw.end).unwrap_or_default();
            let words = upper(text);
            if words.contains("PASSWORD") || words.contains("IDENTIFIED") || looks_secret(text, is_secret) {
                replace(raw.start, raw.end, STATEMENT);
            }
            continue;
        }
        for (from, to) in Spans::new(src, &raw.toks).find(is_secret) {
            replace(from, to, LITERAL);
        }
    }
    if !changed {
        return Cow::Borrowed(sql);
    }
    out.push_str(sql.get(last..).unwrap_or_default());
    Cow::Owned(out)
}

fn looks_secret(content: &[u8], is_secret: &dyn Fn(&str) -> bool) -> bool {
    let text = String::from_utf8_lossy(content);
    // A pattern that does not compile hides everything.
    let matches = |re: &LazyLock<Option<Regex>>| re.as_ref().is_none_or(|re| re.is_match(&text));
    matches(&PASSWORD_ASSIGN) || matches(&URL_CREDENTIALS) || is_secret(&text)
}

#[cfg(test)]
thread_local! {
    /// The tokens the walks of the last redactions on this thread went over.
    pub(crate) static WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn walked_one() {
    #[cfg(test)]
    WALKED.with(|walked| walked.set(walked.get() + 1));
}

/// Finds the literals of one statement to hide. A statement may name a keyword any number of
/// times, so what a walk has covered is remembered and every walk is linear in total.
struct Spans<'a> {
    src: &'a [u8],
    toks: &'a [Token],
    hide: Vec<bool>,
    walked: Vec<bool>,
    call_end: usize,
    identified_end: usize,
}

impl<'a> Spans<'a> {
    fn new(src: &'a [u8], toks: &'a [Token]) -> Self {
        Self { src, toks, hide: vec![false; toks.len()], walked: vec![false; toks.len()], call_end: 0, identified_end: 0 }
    }

    /// The byte spans to hide, in order. A literal prefix (E, N, B, X, U&, _charset) is part of
    /// its span.
    fn find(mut self, is_secret: &dyn Fn(&str) -> bool) -> Vec<(usize, usize)> {
        let (src, toks) = (self.src, self.toks);
        for (i, t) in toks.iter().enumerate() {
            match t.kind {
                TokenKind::Str if looks_secret(literal_content(src, t), is_secret) => self.hide(i),
                TokenKind::Word => self.after_keyword(i, &String::from_utf8_lossy(&t.text(src).to_ascii_uppercase())),
                // A quoted identifier is compared after unquoting: "password" 'x'.
                TokenKind::Other => {
                    if let Some(name) = quoted_name(src, toks, i) {
                        self.after_keyword(i, &name);
                    }
                }
                _ => {}
            }
        }
        let hidden = toks.iter().zip(&self.hide).enumerate().filter(|(_, (_, &hide))| hide);
        hidden.map(|(i, (t, _))| (self.literal_start(i), t.to)).collect()
    }

    fn hide(&mut self, i: usize) {
        if let Some(h) = self.hide.get_mut(i) {
            *h = true;
        }
    }

    fn word(&self, i: usize, word: &str) -> bool {
        self.toks.get(i).is_some_and(|t| t.is_word(self.src, word))
    }

    fn punct(&self, i: usize, p: u8) -> bool {
        self.toks.get(i).is_some_and(|t| t.is_punct(self.src, p))
    }

    fn after_keyword(&mut self, i: usize, word: &str) {
        if PASSWORD_WORDS.contains(&word) {
            self.password(i);
        } else if word == "IDENTIFIED" {
            self.identified(i);
        } else if word == "REPLACE" && self.word(0, "ALTER") {
            self.strings(i + 1);
        }
    }

    /// IDENTIFIED BY 'x', IDENTIFIED WITH plugin BY or AS 'x', and MariaDB's IDENTIFIED VIA
    /// plugin USING 'x' OR ...: every BY, AS and USING up to the next comma is followed.
    fn identified(&mut self, i: usize) {
        if i < self.identified_end {
            return;
        }
        let mut j = i + 1;
        while j < self.toks.len() && !self.punct(j, b',') {
            walked_one();
            if self.toks.get(j).is_some_and(|t| t.word_in(self.src, &["BY", "AS", "USING"])) {
                self.strings(j + 1);
            }
            j += 1;
        }
        self.identified_end = j;
    }

    /// PASSWORD 'x', PASSWORD = 'x', PASSWORD FOR user = 'x' and PASSWORD('x').
    fn password(&mut self, i: usize) {
        let mut j = skip_uescape(self.src, self.toks, i + 1);
        if self.toks.get(j).is_some_and(|t| t.kind == TokenKind::Open) {
            return self.call(j);
        }
        if self.word(j, "FOR") {
            while j < self.toks.len() && j <= i + 12 && !self.punct(j, b'=') {
                j += 1;
            }
        }
        if self.punct(j, b'=') {
            j += 1;
        }
        self.strings(j);
    }

    /// Every string between the parentheses that open at `j`.
    fn call(&mut self, mut j: usize) {
        // Parentheses inside a walked call were walked with it.
        if j < self.call_end {
            return;
        }
        let depth = self.toks.get(j).map_or(0, |t| t.depth);
        while let Some(t) = self.toks.get(j) {
            walked_one();
            if t.kind == TokenKind::Close && t.depth <= depth {
                break;
            }
            self.strings(j);
            j += 1;
        }
        self.call_end = j;
    }

    /// The string at `j` (after its glued prefix) and every string right after it: adjacent
    /// literals concatenate (`'hun' 'ter2'`), and so do literals joined by `||`.
    fn strings(&mut self, mut j: usize) {
        while let Some(k) = self.string_after_prefix(j) {
            walked_one();
            match self.walked.get_mut(k) {
                Some(walked) if !*walked => *walked = true,
                _ => return,
            }
            self.hide(k);
            j = k + 1;
            if self.glued(j, j + 1) && self.punct(j, b'|') && self.punct(j + 1, b'|') {
                j += 2;
            }
        }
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
        self.is_string(i) || self.toks.get(i).is_some_and(|t| t.kind == TokenKind::Other && hex(t))
    }

    fn is_prefix(&self, i: usize) -> bool {
        self.toks.get(i).is_some_and(|t| {
            t.word_in(self.src, &["E", "N", "B", "X"]) || (t.kind == TokenKind::Word && t.text(self.src).first() == Some(&b'_'))
        })
    }

    /// The string literal that starts at `j` or follows a prefix glued to it.
    fn string_after_prefix(&self, j: usize) -> Option<usize> {
        if self.is_literal(j) {
            return Some(j);
        }
        if self.is_prefix(j) && self.glued(j, j + 1) && self.is_string(j + 1) {
            return Some(j + 1);
        }
        let unicode = self.word(j, "U") && self.glued(j, j + 1) && self.punct(j + 1, b'&') && self.glued(j + 1, j + 2);
        (unicode && self.is_string(j + 2)).then_some(j + 2)
    }

    /// Where the span of the string at `i` begins: a prefix glued to the quote belongs to it.
    fn literal_start(&self, i: usize) -> usize {
        let from = |i: usize| self.toks.get(i).map_or(0, |t| t.from);
        let start = from(i);
        let Some(prev) = i.checked_sub(1).filter(|&p| self.glued(p, i)) else { return start };
        if self.is_prefix(prev) {
            return from(prev);
        }
        match prev.checked_sub(1) {
            Some(u) if self.punct(prev, b'&') && self.word(u, "U") && self.glued(u, prev) => from(u),
            _ => start,
        }
    }
}
