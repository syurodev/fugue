//! Purpose: splits SQL text into statements and sorts each one into read, write, ddl or
//! unknown (database.mdx DB-21), names what the agent path never allows and hides the secrets
//! of a statement before it is stored.
//! Owner: Database module (FUG-672); the port of `internal/database/classify`, held to it by
//! the vectors in `testdata/parity.json`.
//! Callers: the Database service of `fugue-hostd`.
//!
//! It has its own tokenizer: comments (PostgreSQL's nested ones, MySQL's `#` and executable
//! comments), quoted strings and names and PostgreSQL dollar quoting are recognised, so a
//! semicolon or a keyword inside them never counts. It fails closed: what the tokenizer cannot
//! prove is unknown, and unknown counts as a write. The text is lexed once for every way the
//! server may read its quotes; when the readings disagree the statements are unknown.
//!
//! Read means only "no write keyword": a SELECT may still call a function with side effects or
//! read a server file. The agent path must also apply [`denied`] and a READ ONLY transaction.
//!
//! The input is a `&str`, so invalid UTF-8 cannot be given. Every pass is linear in the text;
//! the caller bounds its size (1 MiB at the RPC).

mod account;
mod deny;
mod kind;
mod lex;
mod literals;
mod name;
mod number;
mod reading;
mod redact;

pub use deny::denied;
pub use literals::{redact_literals, redact_literals_with};
pub use redact::redact;

#[cfg(test)]
mod tests;

/// The lexical rules of an engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    /// MySQL and MariaDB.
    MySql,
}

/// What a statement does. `Unknown` is anything not provably one of the others and is treated
/// as a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Read,
    Write,
    Ddl,
    Unknown,
}

impl Kind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Ddl => "ddl",
            Self::Unknown => "unknown",
        }
    }
}

/// One statement of the input. Its text is user SQL: `Debug` does not print it.
#[derive(Clone)]
pub struct Statement<'a> {
    /// The statement without its terminating semicolon, comments included, so it runs as typed.
    pub text: &'a str,
    /// Byte offsets of `text` in the input.
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
    /// The first keyword in upper case, empty when there is none.
    pub verb: String,
    /// An UPDATE or DELETE with no WHERE clause.
    pub no_where: bool,
    /// The first token is an opening parenthesis, as in `(ANALYZE)` or `(SELECT 1) UNION ...`.
    /// The agent's EXPLAIN refuses it.
    pub parenthesized: bool,
    /// The statement provably changes only the session or transaction of its own connection.
    session: bool,
}

impl std::fmt::Debug for Statement<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Statement")
            .field("start", &self.start)
            .field("end", &self.end)
            .field("kind", &self.kind)
            .field("no_where", &self.no_where)
            .finish_non_exhaustive()
    }
}

impl Statement<'_> {
    /// Turns the statement into an unknown one. The caller does it when the session's character
    /// set or string rules are not the ones the lexer assumes (UTF-8,
    /// `standard_conforming_strings` on): what the lexer saw as quoted or as a comment may then
    /// be code to the server.
    pub fn distrust(&mut self) {
        self.kind = Kind::Unknown;
        self.session = false;
    }

    /// Whether the statement may change how the server reads the ones after it (SET NAMES,
    /// EXECUTE, CALL, DO ...): the caller reads the session's state again after it runs.
    pub fn alters_session(&self) -> bool {
        self.kind == Kind::Unknown && !self.session
    }

    /// Whether the user's prod warning applies: write, ddl and unknown statements, except those
    /// that are provably session-scoped. Hard limits (the agent path) use `kind`, never this.
    pub fn mutating(&self) -> bool {
        self.kind != Kind::Read && !self.session
    }
}

/// Splits `sql` at top-level semicolons and classifies every statement. Text that holds only
/// white space and comments yields no statement.
pub fn split(sql: &str, dialect: Dialect) -> Vec<Statement<'_>> {
    let src = sql.as_bytes();
    // A NUL ends a MySQL comment and a PostgreSQL query string: a server may read less than
    // was lexed here, so nothing about such a text is proven.
    let nul = src.contains(&0);
    let mut out = Vec::new();
    for raw in reading::scan(src, dialect) {
        if raw.toks.is_empty() && !raw.exec {
            continue;
        }
        // The offsets are at ASCII bytes, so they are character boundaries.
        let Some(text) = sql.get(raw.start..raw.end) else { continue };
        let parenthesized = raw.toks.first().is_some_and(|t| t.kind == lex::TokenKind::Open);
        let mut st = Statement {
            text,
            start: raw.start,
            end: raw.end,
            kind: Kind::Unknown,
            verb: String::new(),
            no_where: false,
            parenthesized,
            session: false,
        };
        // An executable comment or an open quote: nothing is proven, not even the verb.
        if !(raw.exec || raw.bad || nul) {
            kind::classify_into(&mut st, src, &raw.toks, dialect);
        }
        out.push(st);
    }
    out
}

/// The kind of a text that must hold exactly one statement; unknown when it holds none or
/// several.
pub fn classify(sql: &str, dialect: Dialect) -> Kind {
    match split(sql, dialect).as_slice() {
        [one] => one.kind,
        _ => Kind::Unknown,
    }
}
