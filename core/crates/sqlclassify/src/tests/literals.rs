//! Unit tests for `redact_literals`.

use crate::{redact_literals, redact_literals_with, Dialect};

#[test]
fn double_quoted_items_are_replaced_when_requested() {
    let (kept, _) = redact_literals("SELECT \"secret_val\" FROM \"users\" WHERE id = 7", Dialect::Postgres);
    assert!(kept.contains("\"secret_val\"") && !kept.contains('7'), "{kept}");

    let (replaced, changed) = redact_literals_with("SELECT \"secret_val\" FROM \"users\" WHERE id = 7", Dialect::Postgres, true);
    assert!(changed);
    assert!(!replaced.contains("secret_val") && !replaced.contains("users") && !replaced.contains('7'), "{replaced}");
}

#[test]
fn replaces_strings_numbers_and_comments_without_touching_identifiers() {
    let (out, changed) = redact_literals(
        "SELECT id, user_123 FROM users WHERE email = 'alice@example.com' AND pin = 9876 AND score >= 3.14e-2 AND mask = 0x1f AND n = 1_000 -- secret note",
        Dialect::Postgres,
    );
    assert!(changed);
    assert!(out.contains("SELECT id, user_123 FROM users"), "{out}");
    for leak in ["alice@example.com", "9876", "3.14", "0x1f", "1_000", "secret note"] {
        assert!(!out.contains(leak), "leaked {leak} in {out}");
    }
    assert!(out.contains("'«redacted»'") && out.contains("«redacted»") && out.contains("/* «redacted» */"), "{out}");

    let (dq, changed) = redact_literals("SELECT $$dollar body$$, E'esc\\'ape' /* block */", Dialect::Postgres);
    assert!(changed);
    assert!(!dq.contains("dollar body") && !dq.contains("esc") && !dq.contains("block"), "{dq}");

    let (plain, changed) = redact_literals("SELECT id FROM users", Dialect::Postgres);
    assert!(!changed);
    assert_eq!(plain, "SELECT id FROM users");
}

#[test]
fn mysql_strings_and_numbers_are_replaced() {
    let (out, changed) = redact_literals("SELECT 42, 0b1010, 'abc', \"def\" # cmt", Dialect::MySql);
    assert!(changed);
    for leak in ["42", "0b1010", "abc", "def", "cmt"] {
        assert!(!out.contains(leak), "leaked {leak} in {out}");
    }
}

#[test]
fn untokenizable_statements_are_withheld_whole() {
    for (sql, dialect) in [
        ("SELECT 'unclosed", Dialect::Postgres),
        ("SELECT 1\0; SELECT 'secret'", Dialect::Postgres),
        ("SELECT 1abc FROM users", Dialect::Postgres),
        ("SELECT /* unclosed comment 'secret'", Dialect::Postgres),
        ("SELECT /*!50000 'secret' */", Dialect::MySql),
        ("SELECT 'unclosed", Dialect::MySql),
    ] {
        let (out, changed) = redact_literals(sql, dialect);
        assert!(changed, "must mark changed: {sql}");
        assert!(out.contains("withheld"), "must withhold {sql}: got {out}");
        assert!(!out.contains("secret") && !out.contains("unclosed"), "leaked text for {sql}: {out}");
    }
}
