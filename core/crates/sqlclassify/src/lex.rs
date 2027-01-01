//! Purpose: the tokenizer: statements, words, parentheses and quoted items, as one reading of
//! the quotes sees them.
//! Owner: Database module (FUG-672).
//! Callers: this crate only.

use crate::reading::{continues, Variant};
use crate::Dialect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A keyword or bare identifier.
    Word,
    Open,
    Close,
    /// A string literal: `'...'`, a MySQL `"..."` or a dollar-quoted body.
    Str,
    /// A numeric literal (integer, decimal, exponent, hex, binary or octal).
    Num,
    /// A quoted identifier or punctuation.
    Other,
}

/// One lexical item; `from` and `to` are its byte offsets in the input.
#[derive(Clone, Copy)]
pub(crate) struct Token {
    pub kind: TokenKind,
    /// A back-quoted MySQL name: its content is never read as a word, but a rule can tell it
    /// from a number or punctuation.
    pub back_quoted: bool,
    pub depth: u32,
    pub from: usize,
    pub to: usize,
}

impl Token {
    pub fn text<'a>(&self, src: &'a [u8]) -> &'a [u8] {
        src.get(self.from..self.to).unwrap_or_default()
    }

    /// Whether the token is the keyword `word`, in any ASCII case.
    pub fn is_word(&self, src: &[u8], word: &str) -> bool {
        self.kind == TokenKind::Word && self.text(src).eq_ignore_ascii_case(word.as_bytes())
    }

    pub fn word_in(&self, src: &[u8], words: &[&str]) -> bool {
        self.kind == TokenKind::Word && words.iter().any(|w| self.text(src).eq_ignore_ascii_case(w.as_bytes()))
    }

    /// Whether the token is the one punctuation byte `p`.
    pub fn is_punct(&self, src: &[u8], p: u8) -> bool {
        self.kind == TokenKind::Other && self.text(src) == [p]
    }
}

/// The most statements that are read one by one, the most one run takes.
pub(crate) const MAX_STATEMENTS: usize = 1000;

/// One statement as the scanner saw it.
#[derive(Default)]
pub(crate) struct RawStmt {
    pub start: usize,
    pub end: usize,
    pub toks: Vec<Token>,
    /// Where its comments are; an executable one is not among them.
    pub comments: Vec<(usize, usize)>,
    /// It holds a MySQL executable comment (`/*! ... */` or `/*M! ... */`), real SQL the
    /// tokenizer does not read.
    pub exec: bool,
    /// A quote or comment is not closed, or the server may read something else.
    pub bad: bool,
    /// What follows the last statement a run takes: none of it was read.
    pub unscanned: bool,
}

pub(crate) struct Scanner<'a> {
    pub src: &'a [u8],
    pub d: Dialect,
    v: Variant,
    pub pos: usize,
    depth: u32,
    pub cur: RawStmt,
    out: Vec<RawStmt>,
    /// Where the last PostgreSQL `E'...'` string, or a continuation of it, ended.
    escaped_end: Option<usize>,
}

/// `src` as one reading sees it.
pub(crate) fn scan_with(src: &[u8], d: Dialect, v: Variant) -> Vec<RawStmt> {
    let mut s = Scanner { src, d, v, pos: 0, depth: 0, cur: RawStmt::default(), out: Vec::new(), escaped_end: None };
    let (mut statements, mut seen) = (0, 0);
    while s.pos < src.len() {
        s.step();
        // A statement that just ended and held something counts.
        if s.out.len() > seen {
            seen = s.out.len();
            statements += usize::from(s.out.last().is_some_and(|last| !last.toks.is_empty() || last.exec));
            if statements == MAX_STATEMENTS {
                s.leave_the_rest();
                break;
            }
        }
    }
    s.finish(src.len());
    s.out
}

pub(crate) fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c | 0x0b)
}

pub(crate) fn is_word_start(c: u8) -> bool {
    c == b'_' || c >= 0x80 || c.is_ascii_alphabetic()
}

pub(crate) fn is_word_char(c: u8) -> bool {
    is_word_start(c) || c.is_ascii_digit() || c == b'$'
}

impl Scanner<'_> {
    pub fn peek(&self, n: usize) -> u8 {
        self.src.get(self.pos.saturating_add(n)).copied().unwrap_or(0)
    }

    /// Consumes bytes while `ok`, and says how many.
    pub fn skip(&mut self, ok: impl Fn(u8) -> bool) -> usize {
        let start = self.pos;
        while self.src.get(self.pos).is_some_and(|&c| ok(c)) {
            self.pos += 1;
        }
        self.pos - start
    }

    pub fn add(&mut self, kind: TokenKind) {
        self.cur.toks.push(Token { kind, back_quoted: false, depth: self.depth, from: 0, to: 0 });
    }

    /// What follows the last statement that is read is one more, of which nothing is proven.
    fn leave_the_rest(&mut self) {
        if self.src.get(self.pos..).is_some_and(|rest| rest.iter().any(|&c| !is_space(c))) {
            self.add(TokenKind::Other);
            self.cur.bad = true;
            self.cur.unscanned = true;
        }
        self.pos = self.src.len();
    }

    /// Closes the current statement at `end` and starts the next one after it.
    fn finish(&mut self, end: usize) {
        let next = RawStmt { start: end + 1, ..RawStmt::default() };
        let mut stmt = std::mem::replace(&mut self.cur, next);
        stmt.end = end;
        while stmt.end > stmt.start && self.src.get(stmt.end - 1).is_some_and(|&c| is_space(c)) {
            stmt.end -= 1;
        }
        while stmt.start < stmt.end && self.src.get(stmt.start).is_some_and(|&c| is_space(c)) {
            stmt.start += 1;
        }
        // Nothing to keep of an empty statement, and a text may be a million of them.
        if !stmt.toks.is_empty() || !stmt.comments.is_empty() || stmt.exec || stmt.bad {
            self.out.push(stmt);
        }
        self.depth = 0;
    }

    fn step(&mut self) {
        let (start, n) = (self.pos, self.cur.toks.len());
        self.lex();
        // Every step adds at most one token; it spans what the step consumed.
        let to = self.pos.min(self.src.len());
        if let Some(t) = self.cur.toks.get_mut(n) {
            (t.from, t.to) = (start, to);
        }
    }

    fn lex(&mut self) {
        let c = self.peek(0);
        if self.structural(c) || self.comment(c) || self.quote(c) || self.mysql_null(c) {
            return;
        }
        if c == b'$' && self.d == Dialect::Postgres && self.dollar() {
            return;
        }
        if is_word_start(c) {
            self.skip(is_word_char);
            self.add(TokenKind::Word);
        } else if c.is_ascii_digit() || (c == b'.' && self.peek(1).is_ascii_digit()) {
            // A dot after a name is no exception: reading a number only adds a token.
            self.number();
        } else {
            // A NUL ends a MySQL comment early and the text. A `[` outside quotes is nothing to
            // MySQL, but quotes a name under `sql_mode=MSSQL`.
            self.cur.bad |= self.d == Dialect::MySql && (c == 0 || c == b'[');
            self.add(TokenKind::Other);
            self.pos += 1;
        }
    }

    /// `\N` is NULL to MariaDB and to MySQL 5.7, and ends right there: `\NINTO` is `NULL INTO`.
    /// A reader without that rule differs only where more of a word follows.
    fn mysql_null(&mut self, c: u8) -> bool {
        if self.d != Dialect::MySql || c != b'\\' || self.peek(1) != b'N' || (!self.v.server_rules && is_word_char(self.peek(2))) {
            return false;
        }
        self.add(TokenKind::Other);
        self.pos += 2;
        true
    }

    /// White space, the statement end and parentheses.
    fn structural(&mut self, c: u8) -> bool {
        match c {
            _ if is_space(c) => {}
            b';' => self.finish(self.pos),
            b'(' => {
                self.add(TokenKind::Open);
                self.depth = self.depth.saturating_add(1);
            }
            b')' => {
                self.depth = self.depth.saturating_sub(1);
                self.add(TokenKind::Close);
            }
            _ => return false,
        }
        self.pos += 1;
        true
    }

    /// Skips a comment, and says whether there was one here.
    fn comment(&mut self, c: u8) -> bool {
        let start = self.pos;
        if !self.line_comment() {
            if c != b'/' || self.peek(1) != b'*' {
                return false;
            }
            // What the server runs is no comment.
            if self.block_comment() {
                return true;
            }
        }
        self.cur.comments.push((start, self.pos.min(self.src.len())));
        true
    }

    /// Skips a quoted string or name, and says whether there was one here.
    fn quote(&mut self, c: u8) -> bool {
        match c {
            b'\'' => self.single_quoted(),
            b'"' if self.d == Dialect::MySql && !self.v.dq_ident => self.quoted(b'"', TokenKind::Str, self.v.backslash),
            b'"' => self.quoted(b'"', TokenKind::Other, false),
            b'`' if self.d == Dialect::MySql => {
                self.quoted(b'`', TokenKind::Other, false);
                if let Some(t) = self.cur.toks.last_mut() {
                    t.back_quoted = true;
                }
            }
            _ => return false,
        }
        true
    }

    /// A `--` or `#` comment, by the servers' own rules (PostgreSQL scan.l, MySQL and MariaDB
    /// `sql_lex.cc`):
    /// PostgreSQL: `--` always starts one, `\n` or `\r` ends it, `#` is an operator. MySQL:
    /// `#` starts one; `--` only at the end of the text or before white space or a control byte;
    /// only `\n` ends it. A NUL breaks the statement, and a byte of 0x80 or more after `--` is
    /// white space in some client character sets and not in others, so it is flagged.
    fn line_comment(&mut self) -> bool {
        match self.peek(0) {
            b'-' if self.peek(1) == b'-' => {
                if self.d == Dialect::MySql && !self.dash_starts_comment() {
                    return false;
                }
            }
            b'#' if self.d == Dialect::MySql => {}
            _ => return false,
        }
        while let Some(&c) = self.src.get(self.pos) {
            if c == b'\n' || (self.d == Dialect::Postgres && c == b'\r') {
                break;
            }
            self.cur.bad |= self.d == Dialect::MySql && c == 0;
            self.pos += 1;
        }
        true
    }

    fn dash_starts_comment(&mut self) -> bool {
        let Some(&c) = self.src.get(self.pos + 2) else { return true };
        match c {
            0 => {
                self.cur.bad = true;
                true
            }
            c if c <= b' ' || c == 0x7f => true,
            c => {
                self.cur.bad |= c >= 0x80;
                false
            }
        }
    }

    /// Whether it was executable: MySQL's `/*! ... */` and MariaDB's `/*M! ... */` are SQL the
    /// server runs.
    fn block_comment(&mut self) -> bool {
        let executable = self.d == Dialect::MySql && (self.peek(2) == b'!' || (self.peek(2) == b'M' && self.peek(3) == b'!'));
        self.cur.exec |= executable;
        let mut depth = 1usize;
        self.pos += 2;
        while let Some(&c) = self.src.get(self.pos) {
            if self.d == Dialect::Postgres && c == b'/' && self.peek(1) == b'*' {
                depth += 1;
                self.pos += 2;
            } else if c == b'*' && self.peek(1) == b'/' {
                depth -= 1;
                self.pos += 2;
                if depth == 0 {
                    return executable;
                }
            } else {
                self.cur.bad |= self.d == Dialect::MySql && c == 0;
                self.pos += 1;
            }
        }
        self.cur.bad = true;
        executable
    }

    /// Whether a single-quoted string here treats a backslash as an escape: always in an
    /// `E'...'` string, otherwise as the reading says.
    fn backslash_escapes(&self) -> bool {
        if self.v.backslash {
            return true;
        }
        self.d == Dialect::Postgres && self.e_prefixed()
    }

    /// A `'...'` string. PostgreSQL joins to an `E'...'` string the strings that follow it after
    /// a line break, and reads their backslashes as escapes too.
    fn single_quoted(&mut self) {
        let prefixed = self.d == Dialect::Postgres && self.e_prefixed();
        let gap = |end| continues(self.src.get(end..self.pos).unwrap_or_default());
        let continued = self.v.server_rules && self.escaped_end.is_some_and(gap);
        self.quoted(b'\'', TokenKind::Str, continued || self.backslash_escapes());
        self.escaped_end = (prefixed || continued).then_some(self.pos);
    }

    fn e_prefixed(&self) -> bool {
        let back = |n: usize| self.pos.checked_sub(n).and_then(|i| self.src.get(i)).copied();
        matches!(back(1), Some(b'E' | b'e')) && !back(2).is_some_and(is_word_char)
    }

    /// Skips a quoted string or name; a doubled quote is an escaped one.
    fn quoted(&mut self, q: u8, kind: TokenKind, backslash: bool) {
        self.add(kind);
        self.pos += 1;
        while let Some(&c) = self.src.get(self.pos) {
            if (backslash && c == b'\\') || (c == q && self.peek(1) == q) {
                self.pos += 2;
            } else {
                self.pos += 1;
                if c == q {
                    return;
                }
            }
        }
        self.pos = self.src.len();
        self.cur.bad = true;
    }

    /// Skips a PostgreSQL dollar-quoted string, and says whether the `$` began one (`$1` is a
    /// parameter, and a `$` inside a name is part of it).
    fn dollar(&mut self) -> bool {
        if self.pos.checked_sub(1).and_then(|i| self.src.get(i)).is_some_and(|&c| is_word_char(c)) {
            return false;
        }
        let mut end = self.pos + 1;
        while self.src.get(end).is_some_and(|&c| is_word_char(c) && c != b'$') {
            end += 1;
        }
        let digit_first = end > self.pos + 1 && self.peek(1).is_ascii_digit();
        if self.src.get(end) != Some(&b'$') || digit_first {
            return false;
        }
        let Some(tag) = self.src.get(self.pos..=end) else { return false };
        let rest = self.src.get(end + 1..).unwrap_or_default();
        self.add(TokenKind::Str);
        // Linear: a tag holds no `$` but at its ends, so a failed match stops at the next one.
        let close = rest.iter().enumerate().find(|&(i, &c)| c == b'$' && rest.get(i..).is_some_and(|r| r.starts_with(tag)));
        match close {
            Some((i, _)) => self.pos = end + 1 + i + tag.len(),
            None => {
                self.pos = self.src.len();
                self.cur.bad = true;
            }
        }
        true
    }
}
