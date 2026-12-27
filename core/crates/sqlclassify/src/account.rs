//! Purpose: decides whether a statement that names a password is understood well enough to be
//! kept with its literals hidden. What is not is withheld whole.
//! Owner: Database module (FUG-672).
//! Callers: the redaction of this crate.
//!
//! A password word takes its value in a few forms: a literal, `=` or `:=` and a literal, a call,
//! `IDENTIFIED ... BY` a literal. Go hides the literals of those forms and keeps everything else
//! as typed; here any other form withholds the statement.

use std::sync::LazyLock;

use regex::Regex;

use crate::lex::{Token, TokenKind};
use crate::name::{literal_content, quoted_name, skip_uescape, upper};
use crate::redact::{walked_one, Spans};

/// White space is ASCII's, as in the Go host: the host's build of the regex crate has no `\s`, and a
/// pattern that does not compile withholds every literal.
pub(crate) const BODY_PATTERN: &str = concat!(
    r#"(?i)(password|passwd|pwd)[\t\n\x0c\r ]*[=:('"`]|(password|passwd|pwd)[\t\n\x0c\r ]+[^\t\n\x0c\r ]"#,
    r"|identified[\t\n\x0c\r ]+(by|with|via)",
);
/// A literal that is itself a statement or a connection string giving a password.
static BODY: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(BODY_PATTERN).ok());

/// The words that may follow a password word in a statement about an account, where a bare word
/// could be the password itself.
const ACCOUNT_WORDS: &[&str] = &["NULL", "EXPIRE", "HISTORY", "REUSE", "REQUIRE", "VALIDATE", "VERIFY", "LOCK", "UNLOCK", "DEFAULT"];
/// The words that compare a column with what follows.
const COMPARISONS: &[&str] = &["LIKE", "ILIKE", "RLIKE", "REGEXP", "IN", "BETWEEN", "SIMILAR", "GLOB"];

/// The words that take a value further instead of ending it.
const EXTENDING: &[&str] = &["COLLATE", "AT", "OPERATOR", "ESCAPE", "DIV", "MOD"];

/// Where the qualified names begin and the parentheses close, read once for a statement.
struct Layout {
    begins: Vec<usize>,
    closes: Vec<usize>,
    /// The first string of the statement.
    first_string: usize,
}

/// The words that compare or name what stands before them.
const BEFORE_A_NAME: &[&str] = &["AS", "LIKE", "ILIKE", "RLIKE", "REGEXP", "IN", "BETWEEN", "TO", "GLOB"];

/// Whether a name is one a password goes by.
pub(crate) fn names_password(name: &str) -> bool {
    name.contains("PASSWORD") || name.contains("PASSWD") || name == "PWD" || name == "PASSFILE"
}

/// Whether the text of a comment or an unproven statement speaks of a password.
pub(crate) fn mentions_password(text: &[u8]) -> bool {
    let words = upper(text);
    ["PASSWORD", "PASSWD", "PWD", "IDENTIFIED"].iter().any(|w| words.contains(w))
}

impl Spans<'_> {
    fn name(&self, i: usize) -> Option<String> {
        let t = self.toks.get(i)?;
        match t.kind {
            TokenKind::Word => Some(String::from_utf8_lossy(&t.text(self.src).to_ascii_uppercase()).into_owned()),
            TokenKind::Other => quoted_name(self.src, self.toks, i),
            // MySQL with `ANSI_QUOTES` reads a double-quoted word as a name.
            TokenKind::Str => {
                let word = t.text(self.src).strip_prefix(b"\"")?.strip_suffix(b"\"")?;
                word.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_').then(|| upper(word))
            }
            _ => None,
        }
    }

    fn is_name(&self, i: usize, words: &[&str]) -> bool {
        self.toks.get(i).is_some_and(|t| t.word_in(self.src, words))
    }

    /// Whether the statement names a password anywhere.
    pub(crate) fn speaks_of_passwords(&self) -> bool {
        (0..self.toks.len()).any(|i| self.name(i).is_some_and(|n| names_password(&n) || n == "IDENTIFIED"))
    }

    /// Whether something about a password here is not understood. Call it after [`Spans::mark`]:
    /// it hides the values it recognises on the way.
    pub(crate) fn must_withhold(&mut self) -> bool {
        let account = (0..self.toks.len()).any(|i| self.is_name(i, &["USER", "ROLE"])) || self.is_name(0, &["SET"]);
        let layout = self.layout();
        let mut in_a_list = false;
        for i in 0..self.toks.len() {
            let Some(name) = self.name(i) else { continue };
            if name == "IDENTIFIED" {
                if !self.identification_understood(i) {
                    return true;
                }
                continue;
            }
            // The name of an authentication plugin is no password word.
            if !names_password(&name) || i.checked_sub(1).is_some_and(|p| self.is_name(p, &["WITH", "VIA", "OR"])) {
                continue;
            }
            // Where the name begins, its qualifiers included.
            let first = layout.begins.get(i).copied().unwrap_or(i);
            if self.stands_after_a_value(first, i, &layout) || !self.value_understood(i, account, &layout) {
                return true;
            }
            in_a_list |= self.listed(first, i);
        }
        // A list of columns gives their values further on; a body says what it says.
        self.open_literals().any(|(t, content)| (in_a_list && t.kind == TokenKind::Str) || body_names_password(content))
    }

    fn layout(&self) -> Layout {
        let first_string = self.toks.iter().position(|t| t.kind == TokenKind::Str).unwrap_or(self.toks.len());
        let closes = vec![self.toks.len(); self.toks.len()];
        let mut layout = Layout { begins: Vec::with_capacity(self.toks.len()), closes, first_string };
        let mut open = Vec::new();
        for (i, t) in self.toks.iter().enumerate() {
            walked_one();
            let qualified = i.checked_sub(2).filter(|_| self.punct(i - 1, b'.'));
            let begin = qualified.and_then(|q| layout.begins.get(q).copied()).unwrap_or(i);
            layout.begins.push(begin);
            match t.kind {
                TokenKind::Open => open.push(i),
                TokenKind::Close => {
                    if let Some(close) = open.pop().and_then(|o| layout.closes.get_mut(o)) {
                        *close = i;
                    }
                }
                _ => {}
            }
        }
        layout
    }

    /// Whether the name from `first` to `last` is one of several inside parentheses.
    fn listed(&self, first: usize, last: usize) -> bool {
        let is = |k: usize, kind: TokenKind| self.toks.get(k).is_some_and(|t| t.kind == kind);
        let opened = first.checked_sub(1).is_some_and(|p| self.punct(p, b',') || is(p, TokenKind::Open));
        let closed = self.punct(last + 1, b',') || is(last + 1, TokenKind::Close);
        opened && closed && self.toks.get(last).is_some_and(|t| t.depth > 0)
    }

    /// Whether a literal before the name may be its value: an operator, a comparing word or `AS`
    /// stands between them (`md5('x') = password`, `'x' AS password`), or the name follows the
    /// literal as its alias.
    fn stands_after_a_value(&self, first: usize, last: usize, layout: &Layout) -> bool {
        let Some(k) = first.checked_sub(1).filter(|&k| layout.first_string <= k) else { return false };
        let Some(before) = self.toks.get(k) else { return false };
        match before.kind {
            TokenKind::Other => !matches!(before.text(self.src), b"," | b"."),
            TokenKind::Word => {
                let distinct = self.is_name(k, &["FROM"]) && k.checked_sub(1).is_some_and(|d| self.is_name(d, &["DISTINCT"]));
                distinct || self.is_name(k, BEFORE_A_NAME)
            }
            TokenKind::Str => self.punct(last + 1, b',') || self.toks.get(last + 1).is_none() || self.is_name(last + 1, &["FROM"]),
            TokenKind::Open | TokenKind::Close => false,
        }
    }

    /// The literals that stay readable.
    fn open_literals(&self) -> impl Iterator<Item = (&Token, &[u8])> {
        let open = self.toks.iter().zip(&self.hide).filter(|(t, &hide)| !hide && t.kind == TokenKind::Str);
        open.map(|(t, _)| (t, literal_content(self.src, t)))
    }

    /// What stands where the value of the password word at `i` would.
    fn value_understood(&mut self, i: usize, account: bool, layout: &Layout) -> bool {
        let mut j = skip_uescape(self.src, self.toks, i + 1);
        if self.word(j, "FOR") {
            while j < self.toks.len() && j <= i + 12 && !self.punct(j, b'=') {
                walked_one();
                j += 1;
            }
            if !self.punct(j, b'=') {
                return false;
            }
        }
        let Some(t) = self.toks.get(j) else { return true };
        match t.kind {
            TokenKind::Close => true,
            // A call, or a list: nothing may take what it gives further.
            TokenKind::Open => self.value_ends(layout.closes.get(j).copied().unwrap_or(j)),
            TokenKind::Str => self.literals_end_cleanly(j),
            TokenKind::Word if self.string_after_prefix(j).is_some() => self.literals_end_cleanly(j),
            TokenKind::Word if self.is_name(j, COMPARISONS) => false,
            // `IS [NOT] DISTINCT FROM 'x'` compares too.
            TokenKind::Word if self.is_name(j, &["IS"]) => !self.is_name(j + 1, &["DISTINCT"]) && !self.is_name(j + 2, &["DISTINCT"]),
            TokenKind::Word if self.is_name(j, &["NOT"]) => !self.is_name(j + 1, COMPARISONS),
            TokenKind::Word => !account || self.is_name(j, ACCOUNT_WORDS),
            TokenKind::Other => match t.text(self.src) {
                b"," | b"." => true,
                b"=" | b":" | b"!" | b"<" | b">" => self.assigned_understood(j, layout),
                [b'0'..=b'9', ..] => self.value_ends(j),
                _ => false,
            },
        }
    }

    /// The value after the operator that starts at `j`: it is understood to its end, or not.
    fn assigned_understood(&mut self, mut j: usize, layout: &Layout) -> bool {
        while b"=:!<>".iter().any(|&p| self.punct(j, p)) {
            walked_one();
            j += 1;
        }
        if self.string_after_prefix(j).is_some() {
            self.strings(j);
            return self.literals_end_cleanly(j);
        }
        let Some(t) = self.toks.get(j) else { return true };
        let last = match t.kind {
            TokenKind::Word => {
                let mut k = j;
                while self.punct(k + 1, b'.') && self.toks.get(k + 2).is_some() {
                    walked_one();
                    k += 2;
                }
                if self.toks.get(k + 1).is_some_and(|n| n.kind == TokenKind::Open) {
                    // `PASSWORD('x')` only: any other call may hold the password.
                    if k != j || !self.name(j).is_some_and(|n| names_password(&n)) {
                        return false;
                    }
                    layout.closes.get(k + 1).copied().unwrap_or(k)
                } else if k > j || self.is_name(j, &["NULL", "DEFAULT"]) {
                    // A qualified column, or no value at all.
                    k
                } else {
                    return false;
                }
            }
            // A placeholder, a variable or a number.
            TokenKind::Other if matches!(t.text(self.src), [b'?' | b'$' | b'@' | b'0'..=b'9', ..]) => {
                let part = |n: &Token| n.kind == TokenKind::Word || matches!(n.text(self.src), [b'@' | b'$' | b'0'..=b'9', ..]);
                let mut k = j;
                while self.glued(k, k + 1) && self.toks.get(k + 1).is_some_and(part) {
                    walked_one();
                    k += 1;
                }
                k
            }
            TokenKind::Other | TokenKind::Open | TokenKind::Close | TokenKind::Str => return false,
        };
        self.value_ends(last)
    }

    /// Whether the value that ends with the token at `k` is the whole of it: what follows closes,
    /// separates or starts something else.
    fn value_ends(&self, k: usize) -> bool {
        let Some(after) = self.toks.get(k + 1) else { return true };
        match after.kind {
            TokenKind::Close => true,
            TokenKind::Word => !self.glued(k, k + 1) && !self.is_name(k + 1, EXTENDING),
            TokenKind::Other => after.text(self.src) == b",",
            TokenKind::Open | TokenKind::Str => false,
        }
    }

    /// Whether the literal at `j`, with those that join it, is the whole value.
    fn literals_end_cleanly(&self, j: usize) -> bool {
        let Some(mut k) = self.string_after_prefix(j) else { return false };
        loop {
            walked_one();
            let mut next = k + 1;
            if self.punct(next, b'|') && self.punct(next + 1, b'|') {
                next += 2;
            }
            match self.string_after_prefix(next) {
                Some(more) => k = more,
                None => break,
            }
        }
        self.value_ends(k)
    }

    /// `IDENTIFIED BY 'x'`, `IDENTIFIED WITH plugin BY 'x'`, `IDENTIFIED VIA plugin USING ...`.
    fn identification_understood(&mut self, i: usize) -> bool {
        // A walk from an earlier one went over what follows this one, up to the same comma.
        if !self.is_name(i + 1, &["BY", "WITH", "VIA"]) || i < self.checked_end {
            return true;
        }
        let mut j = i + 1;
        while j < self.toks.len() && !self.punct(j, b',') {
            walked_one();
            if self.is_name(j, &["BY", "AS", "USING"]) {
                let value = j + 1;
                let next = self.is_name(value, &["PASSWORD", "RANDOM"]);
                if !next && !(self.string_after_prefix(value).is_some() && self.literals_end_cleanly(value)) {
                    return false;
                }
            }
            j += 1;
        }
        self.checked_end = j;
        true
    }
}

fn body_names_password(content: &[u8]) -> bool {
    BODY.as_ref().is_none_or(|re| re.is_match(&String::from_utf8_lossy(content)))
}
