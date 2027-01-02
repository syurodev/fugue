//! Regression tests for database masking gaps across schema output, key/value redaction,
//! and server error/notice scrubbing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::agent::{mask_agent_text, mask_ddl, mask_table_desc, AgentTextMask};
use crate::catalog::{Column, Ddl, Index, TableDescription};
use crate::scrub::{clean_notice_checked, scrub_checked, PASSWORD_MARKER};

fn held_mask() -> AgentTextMask {
    Arc::new(|s: &str| s.replace("tok'en", "[M]").replace("sec\\ret", "[M]").replace("mix'ed\\val", "[M]"))
}

#[test]
fn schema_mask_matches_escaped_held_values_and_keeps_ordinary_sql() {
    let mask = held_mask();
    let secret_ddl = "CREATE TABLE public.t (\n\
        a text DEFAULT 'tok''en'::text,\n\
        b text DEFAULT E'tok\\'en'::text,\n\
        c text DEFAULT E'sec\\\\ret'::text,\n\
        d text DEFAULT 'mix''ed\\val'::text,\n\
        e text DEFAULT E'mix\\'ed\\\\val'::text,\n\
        f text DEFAULT E'mix''ed\\\\val'::text\n\
    );";
    let mut ddl = Ddl { text: secret_ddl.to_owned(), has_hidden_characters: false, warnings: Vec::new() };
    mask_ddl(&mut ddl, Some(&mask), false);
    for needle in
        ["tok''en", "tok\\'en", "tok'en", "sec\\\\ret", "sec\\ret", "mix''ed\\val", "mix\\'ed\\\\val", "mix''ed\\\\val", "mix'ed\\val"]
    {
        assert!(!ddl.text.contains(needle), "ddl leaked {needle}: {}", ddl.text);
    }
    assert_eq!(ddl.text.matches("'«redacted»'").count(), 6, "ddl={}", ddl.text);

    let mut desc = TableDescription {
        columns: vec![
            Column { default_expression: "'tok''en'::text".to_owned(), ..Default::default() },
            Column { default_expression: "E'sec\\\\ret'::text".to_owned(), ..Default::default() },
        ],
        indexes: vec![Index {
            columns: vec!["((tag = 'tok''en'::text))".to_owned()],
            definition: "CREATE INDEX idx_t ON public.t (tag) WHERE (tag = E'sec\\\\ret'::text)".to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    mask_table_desc(&mut desc, Some(&mask), false);
    assert_eq!(desc.columns[0].default_expression, "'«redacted»'::text");
    assert_eq!(desc.columns[1].default_expression, "'«redacted»'::text");
    assert_eq!(desc.indexes[0].columns[0], "((tag = '«redacted»'::text))");
    assert_eq!(desc.indexes[0].definition, "CREATE INDEX idx_t ON public.t (tag) WHERE (tag = '«redacted»'::text)");

    // Ordinary SQL with escaped quotes/backslashes must remain exactly unchanged.
    let ordinary_ddl =
        "CREATE TABLE public.items (id bigint NOT NULL, owner text DEFAULT 'O''Brien'::text, path text DEFAULT E'C:\\\\tmp\\\\data'::text);";
    let mut ok_ddl = Ddl { text: ordinary_ddl.to_owned(), has_hidden_characters: false, warnings: Vec::new() };
    mask_ddl(&mut ok_ddl, Some(&mask), false);
    assert_eq!(ok_ddl.text, ordinary_ddl);

    let mut ok_desc = TableDescription {
        columns: vec![Column { default_expression: "'O''Brien'::text".to_owned(), ..Default::default() }],
        indexes: vec![Index {
            columns: vec!["(lower(name) = 'alice''s'::text)".to_owned()],
            definition: "CREATE INDEX idx_ok ON public.items (name) WHERE (path = E'C:\\\\tmp'::text)".to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    mask_table_desc(&mut ok_desc, Some(&mask), false);
    assert_eq!(ok_desc.columns[0].default_expression, "'O''Brien'::text");
    assert_eq!(ok_desc.indexes[0].columns[0], "(lower(name) = 'alice''s'::text)");
    assert_eq!(ok_desc.indexes[0].definition, "CREATE INDEX idx_ok ON public.items (name) WHERE (path = E'C:\\\\tmp'::text)");
}

#[test]
fn redact_text_masks_new_password_keys_and_keeps_ordinary_kv() {
    let cases = [
        ("pgpassword=s3cr3t", "pgpassword=[secret:password]"),
        ("PGPASSWORD='s3cr3t' psql", "PGPASSWORD=[secret:password] psql"),
        ("mysql_pwd=s3cr3t", "mysql_pwd=[secret:password]"),
        ("MYSQL_PWD=s3cr3t mysql", "MYSQL_PWD=[secret:password] mysql"),
        ("sslpassword=s3cr3t", "sslpassword=[secret:password]"),
        (
            "postgres://db.local/app?sslpassword=s3cr3t&sslmode=require",
            "postgres://db.local/app?sslpassword=[secret:password]&sslmode=require",
        ),
        // Unchanged ordinary keys.
        ("mypassword=x", "mypassword=x"),
        ("old_pwd=x", "old_pwd=x"),
        ("ssl_password=x", "ssl_password=x"),
        ("passwordless=true", "passwordless=true"),
    ];
    for (input, expected) in cases {
        assert_eq!(mask_agent_text(input, None), expected, "input={input}");
    }
}

#[test]
fn scrub_masks_escaped_password_variants_and_neutralizes_server_marker() {
    let mixed = b"a'b\"c\\d";
    let masked_cases: &[(&[u8], &str, &str)] = &[
        (mixed, "bad a'b\"c\\d end", "bad ‹password› end"),
        (mixed, "bad 'a''b\"c\\d' end", "bad '‹password›' end"),
        (mixed, "bad \"a'b\"\"c\\d\" end", "bad \"‹password›\" end"),
        (mixed, "bad a\\'b\\\"c\\\\d end", "bad ‹password› end"),
        (mixed, "bad a\\'b\"c\\\\d end", "bad ‹password› end"),
        (mixed, "bad a'b\\\"c\\\\d end", "bad ‹password› end"),
        (mixed, "bad a'b\"c\\\\d end", "bad ‹password› end"),
        (mixed, "bad a''b\"c\\\\d end", "bad ‹password› end"),
        (mixed, "bad A''B\"C\\D end", "bad ‹password› end"),
        (mixed, "bad A\\'B\\\"C\\\\D end", "bad ‹password› end"),
        (b"p'w", "bad 'p''w' end", "bad '‹password›' end"),
        (b"p'w", "bad p\\'w end", "bad ‹password› end"),
        (b"p\"w", "bad \"p\"\"w\" end", "bad \"‹password›\" end"),
        (b"p\"w", "bad p\\\"w end", "bad ‹password› end"),
        (b"p\\w", "bad p\\\\w end", "bad ‹password› end"),
    ];
    for &(pw, input, expected) in masked_cases {
        assert_eq!(scrub_checked(input, pw), (expected.to_owned(), false), "scrub input={input}");
        assert_eq!(clean_notice_checked(input, pw), (expected.to_owned(), false), "notice input={input}");
    }

    // Server-sent marker literal cannot spoof our marker.
    for pw in [b"p'w".as_slice(), b"".as_slice()] {
        let spoof = format!("server sent {PASSWORD_MARKER}");
        assert_eq!(scrub_checked(&spoof, pw), ("server sent <password>".to_owned(), false));
        assert_eq!(clean_notice_checked(&spoof, pw), ("server sent <password>".to_owned(), false));
    }
    let combined = format!("server sent {PASSWORD_MARKER} and p''w");
    assert_eq!(scrub_checked(&combined, b"p'w"), (format!("server sent <password> and {PASSWORD_MARKER}"), false));
    assert_eq!(clean_notice_checked(&combined, b"p'w"), (format!("server sent <password> and {PASSWORD_MARKER}"), false));
    let hidden_spoof = "x \u{2039}\u{200B}password\u{203a} y";
    assert_eq!(scrub_checked(hidden_spoof, b"p'w"), ("x <password> y".to_owned(), false));
    assert_eq!(clean_notice_checked(hidden_spoof, b"p'w"), ("x <password> y".to_owned(), false));

    // Ordinary text remains exact and unchanged.
    let ordinary_err = "ERROR: syntax error at or near \"foo\" in 'O''Brien' path C:\\tmp";
    assert_eq!(scrub_checked(ordinary_err, mixed), (ordinary_err.to_owned(), false));
    let ordinary_notice = "NOTICE: relation \"users\" already exists, skipping 'it''s'";
    assert_eq!(clean_notice_checked(ordinary_notice, mixed), (ordinary_notice.to_owned(), false));

    // Linear-time check on 256 KiB repetitive input.
    let big = "a".repeat(256 * 1024);
    let start = Instant::now();
    let (out, cut) = scrub_checked(&big, b"aaaaaaa'b");
    assert!(start.elapsed() < Duration::from_secs(2), "256 KiB scrub took {:?}", start.elapsed());
    assert!(cut && out.len() == 2048);
}
