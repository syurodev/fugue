//! Purpose: replaces every string literal, number literal, and comment in SQL text for agent
//! viewing of another session's history on a connection with sensitive patterns.
//! Owner: Database module (FUG-731).
//! Callers: the agent history tool of `fugue-hostd`.
//!
//! Fails closed: if the text contains a NUL byte or cannot be cleanly tokenized (unclosed quote
//! or comment, ambiguous readings, statement cap exceeded, or MySQL executable comment), the
//! entire text is withheld.

use crate::lex::TokenKind;
use crate::reading::scan;
use crate::Dialect;

const STR_REDACTED: &str = "'«redacted»'";
const DQ_REDACTED: &str = "\"«redacted»\"";
const NUM_REDACTED: &str = "«redacted»";
const COMMENT_REDACTED: &str = "/* «redacted» */";
const WITHHELD: &str = "-- statement withheld: could not be tokenized";

/// Replaces every string literal with `'«redacted»'`, every number literal with `«redacted»`,
/// and every comment with `/* «redacted» */`. Returns `(text, redacted)`.
///
/// Withholds the whole statement when it contains a NUL byte or cannot be tokenized cleanly.
pub fn redact_literals(sql: &str, dialect: Dialect) -> (String, bool) {
    redact_literals_with(sql, dialect, false)
}

/// Like [`redact_literals`], optionally also replacing double-quoted tokens with `"«redacted»"`
/// (used for another session's failed statement on a sensitive connection).
pub fn redact_literals_with(sql: &str, dialect: Dialect, redact_double_quoted: bool) -> (String, bool) {
    let src = sql.as_bytes();
    if src.contains(&0) {
        return (WITHHELD.to_owned(), true);
    }
    let mut hidden: Vec<(usize, usize, &str)> = Vec::new();
    for raw in scan(src, dialect) {
        if raw.bad || raw.unscanned || raw.exec {
            return (WITHHELD.to_owned(), true);
        }
        for tok in &raw.toks {
            match tok.kind {
                TokenKind::Str => hidden.push((tok.from, tok.to, STR_REDACTED)),
                TokenKind::Num => hidden.push((tok.from, tok.to, NUM_REDACTED)),
                TokenKind::Other if redact_double_quoted && tok.text(src).first() == Some(&b'"') => {
                    hidden.push((tok.from, tok.to, DQ_REDACTED));
                }
                TokenKind::Word | TokenKind::Open | TokenKind::Close | TokenKind::Other => {}
            }
        }
        for &(from, to) in &raw.comments {
            hidden.push((from, to, COMMENT_REDACTED));
        }
    }
    if hidden.is_empty() {
        return (sql.to_owned(), false);
    }
    hidden.sort_unstable();
    let mut out = String::with_capacity(sql.len());
    let mut last = 0usize;
    for (from, to, with) in hidden {
        if from >= last {
            out.push_str(sql.get(last..from).unwrap_or_default());
            out.push_str(with);
            last = to;
        }
    }
    out.push_str(sql.get(last..).unwrap_or_default());
    (out, true)
}
