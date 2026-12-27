//! What the port adds to Go, the bounds of its work and its own invariants.

use proptest::prelude::*;

use crate::redact::WALKED;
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

#[test]
fn debug_does_not_print_the_sql() {
    let text = format!("{:?}", split("hunter2 SELECT 'hunter2'", Dialect::Postgres));
    assert!(!text.to_lowercase().contains("hunter2"), "{text}");
}

/// A walk repeated for every keyword or quote would go over millions of tokens here.
#[test]
fn the_work_grows_with_the_text_only() {
    const SIZE: usize = 1 << 16;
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
    ];
    // One call over a long run of adjacent strings: each of its tokens leads to the rest of the run.
    let call = format!("PASSWORD({}", fill("'a' "));
    for sql in repeated.into_iter().map(fill).chain([call]) {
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
