//! Purpose: replaces the secrets in statements before the query history keeps them
//! (database.mdx DB-16).
//! Owner: Database module (FUG-672).
//! Callers: the query history of the Database service.
//!
//! A statement in which a password word stands anywhere loses every literal; another loses the
//! literals that hold a URL with credentials or that `is_secret` says are secret.
//!
//! A statement is replaced whole when masking may not be enough (`account.rs`), holds an executable
//! comment with a quote, or cannot be proven by the tokenizer and speaks of a password or looks like
//! it holds a secret. Every comment is replaced. When some statement cannot be proven and any way of
//! reading the text finds a password or a literal to hide, the boundaries are not to be trusted and
//! the whole text goes.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use crate::account::{mentions_password, Statement};
use crate::reading::{readings, scan};
use crate::Dialect;

/// What stands for a hidden literal and for a withheld statement.
const LITERAL: &str = "'«redacted»'";
const STATEMENT: &str = "-- statement withheld: it may hold a password";
const COMMENT: &str = "/* «redacted» */";

/// White space is ASCII's, as in the Go host: its build of the regex crate has no `\s`.
pub(crate) const URL_PATTERN: &str = r"://[^/\t\n\x0c\r :@]*:[^@\t\n\x0c\r ]+@";
static URL_CREDENTIALS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(URL_PATTERN).ok());

/// `sql` with its secrets hidden: borrowed when nothing was, owned when something was.
pub fn redact<'a>(sql: &'a str, dialect: Dialect, is_secret: &dyn Fn(&str) -> bool) -> Cow<'a, str> {
    let src = sql.as_bytes();
    let mut hidden: Vec<(usize, usize, &str)> = Vec::new();
    let (mut unproven, mut about_passwords) = (false, false);
    for raw in scan(src, dialect) {
        if raw.unscanned {
            // What was not read may hold anything.
            unproven = true;
            hidden.push((raw.start, raw.end, STATEMENT));
            continue;
        }
        let text = src.get(raw.start..raw.end).unwrap_or_default();
        let statement = Statement { src, toks: &raw.toks };
        // The text of a statement holds its comments.
        let speaks = mentions_password(text) || statement.names_a_password();
        about_passwords |= speaks;
        // The literals of an executable comment are not read, so any quote there may be one.
        let quoted = raw.exec && text.iter().any(|&c| c == b'\'' || c == b'"');
        let withheld = if raw.bad || raw.exec {
            unproven = true;
            quoted || speaks || looks_secret(text, is_secret)
        } else {
            speaks && statement.may_show_a_value()
        };
        if withheld {
            about_passwords = true;
            hidden.push((raw.start, raw.end, STATEMENT));
            continue;
        }
        if !(raw.bad || raw.exec) {
            let secret = statement.literals().filter(|&(content, ..)| speaks || looks_secret(content, is_secret));
            hidden.extend(secret.map(|(_, from, to)| (from, to, LITERAL)));
        }
        // What a comment says cannot be judged: every one is masked.
        hidden.extend(raw.comments.iter().map(|&(from, to)| (from, to, COMMENT)));
    }
    // Where the boundaries are not proven, any way of reading the text may show a password.
    if unproven && (about_passwords || another_reading_hides(src, dialect, is_secret)) {
        return Cow::Owned(STATEMENT.to_owned());
    }
    if hidden.is_empty() {
        return Cow::Borrowed(sql);
    }
    hidden.sort_unstable();
    let mut out = String::new();
    let mut last = 0;
    for (from, to, with) in hidden {
        // A comment inside a hidden span went with it.
        if from >= last {
            out.push_str(sql.get(last..from).unwrap_or_default());
            out.push_str(with);
            last = to;
        }
    }
    out.push_str(sql.get(last..).unwrap_or_default());
    Cow::Owned(out)
}

/// Whether some way of reading the text finds a password, or a literal to hide, in it.
fn another_reading_hides(src: &[u8], dialect: Dialect, is_secret: &dyn Fn(&str) -> bool) -> bool {
    readings(src, dialect).flatten().any(|raw| {
        let statement = Statement { src, toks: &raw.toks };
        statement.names_a_password() || statement.literals().any(|(content, ..)| looks_secret(content, is_secret))
    })
}

fn looks_secret(content: &[u8], is_secret: &dyn Fn(&str) -> bool) -> bool {
    let text = String::from_utf8_lossy(content);
    // A pattern that does not compile hides everything.
    URL_CREDENTIALS.as_ref().is_none_or(|re| re.is_match(&text)) || is_secret(&text)
}
