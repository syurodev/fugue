//! Purpose: one numeric token, ended where the server's lexer ends it, because a keyword glued
//! to a number is a keyword to the server: `SELECT 1e1INTO @v` writes `@v` (FUG-309).
//! Owner: Database module (FUG-672).
//! Callers: the tokenizer of this crate.
//!
//! MySQL and MariaDB: `digits[.digits][e[+-]digits]` with a leading or trailing dot, the token
//! ends there; 0x and 0b numbers end at the first byte that is no such digit; a number that an
//! identifier character follows without being a real number (1INTO, 1eINTO, 0x1INTO) is one
//! identifier. PostgreSQL 17 rejects glued text and 14 splits it, so it is flagged.

use crate::lex::{is_word_char, Scanner, TokenKind};
use crate::Dialect;

impl Scanner<'_> {
    pub(crate) fn number(&mut self) {
        match self.d {
            Dialect::MySql => self.mysql_number(),
            Dialect::Postgres => self.postgres_number(),
        }
    }

    /// PostgreSQL 16 and later accept an underscore inside a number.
    fn skip_digits(&mut self) {
        let pg = self.d == Dialect::Postgres;
        self.skip(|c| c.is_ascii_digit() || (pg && c == b'_'));
    }

    /// `e[+-]digits`, when the digits are there.
    fn exponent(&mut self) {
        if !matches!(self.peek(0), b'e' | b'E') {
            return;
        }
        let i = if matches!(self.peek(1), b'+' | b'-') { 2 } else { 1 };
        if self.peek(i).is_ascii_digit() {
            self.pos += i;
            self.skip_digits();
        }
    }

    fn decimal(&mut self) {
        self.skip_digits();
        if self.peek(0) == b'.' {
            self.pos += 1;
            self.skip_digits();
        }
        self.exponent();
    }

    /// Consumes a 0x, 0b (and, on PostgreSQL, 0o) number and says how many digits it had;
    /// `None` when the text is no such number.
    fn radix(&mut self) -> Option<usize> {
        if self.peek(0) != b'0' {
            return None;
        }
        let pg = self.d == Dialect::Postgres;
        // PostgreSQL takes 0X1F and 0B1; MySQL reads those as identifiers.
        let prefix = if pg { self.peek(1) | 0x20 } else { self.peek(1) };
        let digit: fn(u8) -> bool = match prefix {
            b'x' => |c| c.is_ascii_hexdigit(),
            b'b' => |c| c == b'0' || c == b'1',
            b'o' if pg => |c| c.is_ascii_digit(),
            _ => return None,
        };
        self.pos += 2;
        Some(self.skip(|c| digit(c) || (pg && c == b'_')))
    }

    fn mysql_number(&mut self) {
        let start = self.pos;
        if let Some(digits) = self.radix() {
            if digits == 0 || is_word_char(self.peek(0)) {
                return self.identifier();
            }
            return self.add(TokenKind::Other);
        }
        self.decimal();
        let real = self.src.get(start..self.pos).unwrap_or_default().iter().any(|c| matches!(c, b'.' | b'e' | b'E'));
        self.mysql_dropped_text(start);
        // A plain integer with an identifier character after it, or an exponent mark without
        // digits, is an identifier (a table may be named 2024_sales).
        if is_word_char(self.peek(0)) && !real {
            return self.identifier();
        }
        self.add(TokenKind::Other);
    }

    /// The one spot where the MySQL lexer throws text away: after a dot number an e or E that
    /// no exponent follows makes it drop the number, the mark, the sign and the next byte
    /// (`1.e-- 1 INTO @v` is `SELECT -1 INTO @v` on 8.4). An integer with an e and a sign
    /// without digits is flagged for the same reason.
    fn mysql_dropped_text(&mut self, start: usize) {
        if !matches!(self.peek(0), b'e' | b'E') {
            return;
        }
        let dotted = self.src.get(start..self.pos).unwrap_or_default().contains(&b'.');
        self.cur.bad |= dotted || matches!(self.peek(1), b'+' | b'-');
    }

    /// The rest of an identifier that began where the number did.
    fn identifier(&mut self) {
        self.skip(is_word_char);
        self.add(TokenKind::Word);
    }

    fn postgres_number(&mut self) {
        if self.radix().is_none() {
            self.decimal();
        }
        if is_word_char(self.peek(0)) {
            self.cur.bad = true;
            self.skip(is_word_char);
        }
        self.add(TokenKind::Other);
    }
}
