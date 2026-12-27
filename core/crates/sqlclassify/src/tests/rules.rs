//! What the port adds to Go, the bounds of its work and its own invariants.

use proptest::prelude::*;

use crate::account::BODY_PATTERN;
use crate::redact::{PASSWORD_PATTERN, URL_PATTERN, WALKED};
use crate::{classify, denied, redact, split, Dialect, Kind};

const BOTH: [Dialect; 2] = [Dialect::Postgres, Dialect::MySql];
const NEVER: &dyn Fn(&str) -> bool = &|_| false;

#[test]
fn a_nul_byte_leaves_nothing_proven() {
    for d in BOTH {
        for sql in ["SELECT 1\0", "SELECT '\0'", "SELECT 1; -- \0 DELETE FROM t", "SELECT 1 /* \0 */"] {
            assert_eq!(classify(sql, d), Kind::Unknown, "{d:?} {sql:?}");
            assert!(split(sql, d).iter().all(|s| s.kind == Kind::Unknown && s.verb.is_empty()), "{sql:?}");
        }
    }
}

#[test]
fn an_unproven_statement_that_looks_like_it_holds_a_secret_is_withheld() {
    let scanner: &dyn Fn(&str) -> bool = &|s| s.contains("AKIA");
    for sql in ["SELECT 'postgres://app:hunter2@db/x", "SELECT 'host=h password = hunter2", "SELECT 'AKIA hunter2"] {
        for d in BOTH {
            let out = redact(sql, d, scanner);
            assert!(!out.contains("hunter2"), "{d:?} {sql:?} gave {out:?}");
        }
    }
    assert_eq!(redact("SELECT 'abc", Dialect::Postgres, scanner), "SELECT 'abc");
}

/// A string continued after an `E'...'` string keeps its escapes, so what follows is code.
#[test]
fn an_escape_string_goes_on_over_a_line_break() {
    for sql in [
        "SELECT E'a'\n'\\'' , \"pg_read_file\" /*'*/ ('/etc/passwd')",
        "SELECT E'a' -- c\r\n  'b'\n'\\'' , 'x\\' , \"pg_read_file\" ('/etc/passwd') --'",
    ] {
        assert_eq!(denied(sql, Dialect::Postgres).as_deref(), Some("PG_READ_FILE"), "{sql:?}");
    }
    assert_eq!(classify("SELECT E'a'\n'b'", Dialect::Postgres), Kind::Read);
}

/// The reading without the rule is kept: what only it sees still counts.
#[test]
fn a_continued_string_two_readers_differ_on_proves_nothing() {
    assert_eq!(classify("SELECT E''\n'\\' INTO x --'", Dialect::Postgres), Kind::Unknown);
    assert_eq!(denied("E''\n'\\'pg_(00000", Dialect::Postgres).as_deref(), Some("PG_"));
}

#[test]
fn a_name_with_a_uescape_clause_is_still_a_call() {
    for (sql, name) in [
        ("SELECT U&\"pg_reload_conf\" UESCAPE '!' ()", "PG_RELOAD_CONF"),
        ("SELECT U&\"!0070g_read_file\" UESCAPE E'!' ('/etc/passwd')", "PG_READ_FILE"),
        ("SELECT U&\"!0070g_read_file\" UESCAPE $$!$$ ('/etc/passwd')", "PG_READ_FILE"),
    ] {
        assert_eq!(denied(sql, Dialect::Postgres).as_deref(), Some(name), "{sql:?}");
    }
    // An escape character that cannot be told: the name may be any name.
    assert!(denied("SELECT U&\"!0070g_read_file\" UESCAPE E'\\x21' ('x')", Dialect::Postgres).is_some());
}

/// Whatever one way of reading the quotes sees is enough, and a quoted name only one of them
/// sees proves nothing.
#[test]
fn every_way_of_reading_the_quotes_counts() {
    assert_eq!(denied("SELECT \"load_file\"('/etc/passwd')", Dialect::MySql).as_deref(), Some("LOAD_FILE"));
    assert_eq!(denied("SELECT * FROM \"mysql\".\"user\"", Dialect::MySql).as_deref(), Some("MYSQL"));
    assert_eq!(denied("SELECT 'a\\'' , \"pg_sleep\"", Dialect::Postgres).as_deref(), Some("PG_SLEEP"));
    assert_eq!(classify("SELECT 'a\\' , \"q\" /*'*/", Dialect::Postgres), Kind::Unknown);
    assert_eq!(classify("SELECT \"a\" FROM t", Dialect::MySql), Kind::Read);
}

#[test]
fn null_written_as_backslash_n_ends_where_it_ends() {
    for sql in ["SELECT \\NINTO OUTFILE '/tmp/x'", "SELECT 1 FROM t WHERE a <=> \\NFOR UPDATE"] {
        // MariaDB writes, MySQL 8 refuses the text: it is not a read.
        assert_eq!(classify(sql, Dialect::MySql), Kind::Unknown, "{sql:?}");
    }
    assert_eq!(denied("SELECT \\Nload_file('x')", Dialect::MySql).as_deref(), Some("LOAD_FILE"));
    assert_eq!(classify("SELECT \\N", Dialect::MySql), Kind::Read);
}

#[test]
fn debug_does_not_print_the_sql() {
    let text = format!("{:?}", split("hunter2 SELECT 'hunter2'", Dialect::Postgres));
    assert!(!text.to_lowercase().contains("hunter2"), "{text}");
}

/// A walk repeated for every keyword or quote would go over millions of tokens here.
#[test]
fn the_work_grows_with_the_text_only() {
    const SIZE: usize = 1 << 15;
    let fill = |atom: &str| atom.repeat(SIZE / atom.len());
    let repeated = [
        "PASSWORD(",
        "PASSWORD ('a' 'a' ",
        "IDENTIFIED BY 'a' ",
        "PASSWORD 'a' 'a' ",
        "$a ",
        "$abcdefgh$",
        "(",
        ";",
        "/* ",
        "'a' ",
        "UPDATE ",
        "DELETE x) ",
        "password.",
        "\"password.\"",
        "IDENTIFIED WITH x ",
        "IDENTIFIED BY 'a' || ",
        "password = a.",
        "password ====",
        "PASSWORD(PASSWORD ",
    ];
    // One call over a long run of adjacent strings: each of its tokens leads to the rest of the run.
    let call = format!("PASSWORD({}", fill("'a' "));
    let qualified = format!("SELECT {}", fill("password."));
    for sql in repeated.into_iter().map(fill).chain([call, qualified]) {
        for d in BOTH {
            let _ = split(&sql, d);
            let _ = denied(&sql, d);
            WALKED.set(0);
            let _ = redact(&sql, d, NEVER);
            assert!(WALKED.get() <= 4 * sql.len(), "{d:?} {:?} walked {}", sql.get(..32), WALKED.get());
        }
    }
    let tag = format!("${}$", "a".repeat(SIZE / 2));
    let sql = format!("{tag}{}", "$aaaaaaaa".repeat(SIZE / 8));
    assert_eq!(classify(&sql, Dialect::Postgres), Kind::Unknown);
}

/// A development dependency turns on parts of the regex crate that the host's build has not: the
/// tests would not see a pattern that needs them.
#[test]
fn no_pattern_needs_a_class_the_host_does_not_build() {
    for pattern in [BODY_PATTERN, PASSWORD_PATTERN, URL_PATTERN] {
        for class in ["\\s", "\\S", "\\w", "\\W", "\\d", "\\D", "\\b", "\\B", "\\p"] {
            assert!(!pattern.contains(class), "{class} in {pattern}");
        }
    }
}

/// Pieces that open, close and disguise: random bytes alone rarely reach a rule.
fn sql() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        proptest::sample::select(vec![
            "SELECT",
            "INTO",
            "FOR",
            "UPDATE",
            "DELETE",
            "WITH",
            "EXPLAIN",
            "DESCRIBE",
            "SET",
            "SHOW",
            "PASSWORD",
            "IDENTIFIED",
            "BY",
            "U",
            "&",
            "E",
            "UESCAPE",
            "'",
            "\"",
            "`",
            "\\",
            "$",
            "$a$",
            "--",
            "#",
            "/*",
            "*/",
            "/*!",
            "(",
            ")",
            ";",
            ",",
            "=",
            "||",
            ".",
            "1",
            "1.e",
            "0x",
            " ",
            "\n",
            "\r",
            "é",
            "ſ",
            "ı",
            "\u{a0}",
            "\0",
            "+",
            "-",
            "pg_",
            "LOAD",
            "DATA",
            "MYSQL",
        ])
        .prop_map(str::to_owned),
        "\\PC{0,3}",
    ];
    proptest::collection::vec(atom, 0..40).prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_text_is_read_without_a_panic(sql in sql()) {
        for d in BOTH {
            let mut previous = 0;
            for s in split(&sql, d) {
                prop_assert!(s.start >= previous && s.end >= s.start);
                prop_assert_eq!(s.text, &sql[s.start..s.end]);
                previous = s.end;
            }
            let _ = denied(&sql, d);
            let _ = redact(&sql, d, NEVER);
        }
    }
}
