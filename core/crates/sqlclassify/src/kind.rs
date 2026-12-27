//! Purpose: the rules that give a tokenized statement its kind, warning and session scope.
//! Owner: Database module (FUG-672).
//! Callers: `split` of this crate.

use crate::lex::{Token, TokenKind};
use crate::{Dialect, Kind, Statement};

/// The words after which a statement is a plain read.
const READ_VERBS: &[&str] = &["VALUES", "TABLE", "SHOW", "DESCRIBE", "DESC"];
const WRITE_VERBS: &[&str] = &["INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE", "UPSERT", "COPY", "LOAD", "IMPORT"];
const DDL_VERBS: &[&str] = &[
    "CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "COMMENT", "GRANT", "REVOKE", "REINDEX", "VACUUM", "CLUSTER", "ANALYZE", "ANALYSE",
    "REFRESH", "OPTIMIZE", "REPAIR",
];
/// A CTE with one of these changes data.
const DML: &[&str] = &["INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE"];
/// The words that start a statement EXPLAIN may be given.
const EXPLAINABLE: &[&str] = &[
    "SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE", "VALUES", "TABLE", "CREATE", "ALTER", "DROP", "TRUNCATE", "CALL",
    "DO", "EXECUTE", "DECLARE", "REFRESH", "COPY", "LOAD",
];
/// The words that take a MySQL SET beyond the plain session settings.
const MYSQL_SET_ESCAPES: &[&str] = &[
    "GLOBAL",
    "PERSIST",
    "PERSIST_ONLY",
    "PASSWORD",
    "DEFAULT",
    "RESOURCE",
    "NAMES",
    "CHARACTER",
    "CHARSET",
    "CHARACTER_SET_CLIENT",
    "SQL_MODE",
    "STATEMENT",
];

/// Fills the kind, verb, warning and session scope of a statement the lexer could prove.
pub(crate) fn classify_into(st: &mut Statement<'_>, src: &[u8], toks: &[Token], d: Dialect) {
    // The leading parentheses are dropped: the tokens from the first word.
    let Some(first) = toks.iter().position(|t| t.kind != TokenKind::Open) else { return };
    let toks = toks.get(first..).unwrap_or_default();
    let Some(head) = toks.first().filter(|t| t.kind == TokenKind::Word) else { return };
    st.verb = String::from_utf8_lossy(&head.text(src).to_ascii_uppercase()).into_owned();
    st.kind = Rules { src, d }.kind_of(&st.verb, toks);
    st.no_where = Rules { src, d }.no_where(toks);
    st.session = Rules { src, d }.session_scoped(&st.verb, toks);
}

#[derive(Clone, Copy)]
struct Rules<'a> {
    src: &'a [u8],
    d: Dialect,
}

impl Rules<'_> {
    fn has_word(self, toks: &[Token], words: &[&str]) -> bool {
        toks.iter().any(|t| t.word_in(self.src, words))
    }

    /// `verb` is the upper-case first word of `toks`.
    fn kind_of(self, verb: &str, toks: &[Token]) -> Kind {
        match verb {
            // INTO and the locking clauses apply to TABLE and VALUES too.
            "SELECT" | "VALUES" | "TABLE" => self.select_kind(toks),
            "WITH" => self.with_kind(toks),
            "EXPLAIN" => self.explain_kind(toks),
            "DESCRIBE" | "DESC" => self.describe_kind(toks),
            v if READ_VERBS.contains(&v) => Kind::Read,
            v if WRITE_VERBS.contains(&v) => Kind::Write,
            v if DDL_VERBS.contains(&v) => Kind::Ddl,
            _ => Kind::Unknown,
        }
    }

    /// SELECT ... INTO creates a table (or writes a file or variable), and a locking clause
    /// takes row locks, so both are writes.
    fn select_kind(self, toks: &[Token]) -> Kind {
        let word = |i: usize, w: &str| toks.get(i).is_some_and(|t| t.is_word(self.src, w));
        let writes = toks.iter().enumerate().any(|(i, t)| {
            t.is_word(self.src, "INTO")
                || (t.is_word(self.src, "FOR") && toks.get(i + 1).is_some_and(|n| n.word_in(self.src, &["UPDATE", "SHARE", "NO", "KEY"])))
                || (t.is_word(self.src, "LOCK") && word(i + 1, "IN") && word(i + 2, "SHARE"))
        });
        if writes {
            Kind::Write
        } else {
            Kind::Read
        }
    }

    /// A CTE may hold a data-modifying statement, at any depth.
    fn with_kind(self, toks: &[Token]) -> Kind {
        if self.has_word(toks, DML) {
            return Kind::Write;
        }
        if !self.has_word(toks, &["SELECT", "VALUES", "TABLE"]) {
            return Kind::Unknown;
        }
        self.select_kind(toks)
    }

    /// EXPLAIN ANALYZE runs the statement, so what follows decides, and an explained statement
    /// that is not a read counts as a write.
    fn explain_kind(self, toks: &[Token]) -> Kind {
        let kind = self.explained_kind(toks);
        // `INTO`, a locking clause or a changing word anywhere, in parentheses too, is no read.
        // `REPLACE(` and `INSERT(` are functions.
        let changes = |(i, t): (usize, &Token)| t.word_in(self.src, DML) && toks.get(i + 1).is_none_or(|n| n.kind != TokenKind::Open);
        if kind == Kind::Read && (self.select_kind(toks) == Kind::Write || toks.iter().enumerate().any(changes)) {
            return Kind::Write;
        }
        kind
    }

    /// The kind of the statement an EXPLAIN explains.
    fn explained_kind(self, toks: &[Token]) -> Kind {
        let mut i = 1;
        if toks.get(i).is_some_and(|t| t.kind == TokenKind::Open) {
            i = skip_group(toks, i);
        }
        let inner = toks.iter().enumerate().skip(i).find(|(_, t)| t.depth == 0 && t.word_in(self.src, EXPLAINABLE));
        if let Some((i, t)) = inner {
            let verb = String::from_utf8_lossy(&t.text(self.src).to_ascii_uppercase()).into_owned();
            // An explainable word is never EXPLAIN or DESCRIBE, so this recurses once.
            return match self.kind_of(&verb, toks.get(i..).unwrap_or_default()) {
                kind @ (Kind::Read | Kind::Unknown) => kind,
                Kind::Write | Kind::Ddl => Kind::Write,
            };
        }
        match self.d {
            Dialect::MySql => Kind::Read, // EXPLAIN <table> describes it
            Dialect::Postgres => Kind::Unknown,
        }
    }

    /// MySQL's DESC and DESCRIBE are EXPLAIN. With a statement, ANALYZE or FORMAT after them
    /// they plan or run it, and a plan is never a plain read.
    fn describe_kind(self, toks: &[Token]) -> Kind {
        let planned =
            toks.get(1).is_some_and(|t| t.word_in(self.src, EXPLAINABLE) || t.word_in(self.src, &["ANALYZE", "ANALYSE", "FORMAT"]));
        match self.explained_kind(toks) {
            // What would make an EXPLAIN a write leaves this one unproven, never to be approved.
            Kind::Read if planned || self.explain_kind(toks) != Kind::Read => Kind::Unknown,
            kind => kind,
        }
    }

    /// An UPDATE or DELETE that is the statement itself (or follows the CTEs of a WITH), with
    /// no WHERE of its own. FOR UPDATE, ON DUPLICATE KEY UPDATE or a subquery's WHERE does not
    /// count.
    fn no_where(self, toks: &[Token]) -> bool {
        let statement = |i: usize| i == 0 || toks.get(i - 1).is_some_and(|p| p.kind == TokenKind::Close);
        let found = toks.iter().enumerate().find(|&(i, t)| t.depth == 0 && t.word_in(self.src, &["UPDATE", "DELETE"]) && statement(i));
        found.is_some_and(|(i, _)| !toks.iter().skip(i + 1).any(|u| u.depth == 0 && u.is_word(self.src, "WHERE")))
    }

    /// Whether the statement provably changes only the session or transaction of its own
    /// connection: BEGIN, END, SAVEPOINT, RELEASE, USE, START TRANSACTION, COMMIT and ROLLBACK
    /// (not of a prepared transaction), PostgreSQL SET and RESET, and MySQL SET unless it
    /// reaches beyond the session or changes how the server reads the next statement. A quoted
    /// token hides which variable a MySQL SET assigns, so it is not exempt either (FUG-310).
    fn session_scoped(self, verb: &str, toks: &[Token]) -> bool {
        match verb {
            "BEGIN" | "END" | "SAVEPOINT" | "RELEASE" | "USE" => true,
            "START" => toks.get(1).is_some_and(|t| t.is_word(self.src, "TRANSACTION")),
            "COMMIT" | "ROLLBACK" => !self.has_word(toks, &["PREPARED"]),
            "RESET" => self.d == Dialect::Postgres,
            "SET" => {
                self.d == Dialect::Postgres
                    || (!self.has_word(toks, MYSQL_SET_ESCAPES) && !toks.iter().any(|t| t.kind == TokenKind::Str || t.back_quoted))
            }
            _ => false,
        }
    }
}

/// The index after the parenthesized group that opens at `i`.
fn skip_group(toks: &[Token], mut i: usize) -> usize {
    let mut depth = 0i64;
    while let Some(t) = toks.get(i) {
        match t.kind {
            TokenKind::Open => depth += 1,
            TokenKind::Close => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    i
}
