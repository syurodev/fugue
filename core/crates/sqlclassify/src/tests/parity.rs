//! Parity with `internal/database/classify` through `testdata/parity.json`, which the Go test
//! `TestParityVectorsAreCurrent` writes: every string of the Go tests, the shared split table
//! and seeded random lines, read in both dialects.

use serde::Deserialize;

use crate::{denied, redact, split, Dialect};

#[derive(Deserialize)]
struct Vector {
    sql: String,
    pg: Reading,
    my: Reading,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Reading {
    s: Vec<Stmt>,
    d: String,
    r: Option<String>,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Stmt {
    a: usize,
    b: usize,
    k: String,
    v: String,
    w: bool,
    p: bool,
    m: bool,
    l: bool,
}

/// What the Go test counts as a secret where the host has its scanner.
fn is_secret(s: &str) -> bool {
    s.contains("AKIAABCDEFGHIJKLMNOP")
}

fn read(sql: &str, d: Dialect) -> Reading {
    let statements = split(sql, d).into_iter().map(|s| Stmt {
        a: s.start,
        b: s.end,
        k: s.kind.as_str().to_owned(),
        m: s.mutating(),
        l: s.alters_session(),
        v: s.verb,
        w: s.no_where,
        p: s.parenthesized,
    });
    let redacted = match redact(sql, d, &is_secret) {
        std::borrow::Cow::Owned(out) => Some(out),
        std::borrow::Cow::Borrowed(_) => None,
    };
    Reading { s: statements.collect(), d: denied(sql, d).unwrap_or_default(), r: redacted }
}

/// Whether the port differs only in withholding a statement the Go host keeps.
fn withholds_more(port: &Reading, go: &Reading) -> bool {
    let withheld = port.r.as_deref().is_some_and(|r| r.contains("statement withheld"));
    withheld && port.s == go.s && port.d == go.d
}

#[test]
fn reads_every_vector_as_go_does() {
    let vectors: Vec<Vector> = serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap();
    assert!(vectors.len() > 2000, "{}", vectors.len());
    let mut differ = Vec::new();
    let (mut reads, mut denials, mut hidden, mut withheld) = (0, 0, 0, 0);
    for v in &vectors {
        for (d, go) in [(Dialect::Postgres, &v.pg), (Dialect::MySql, &v.my)] {
            let port = read(&v.sql, d);
            reads += port.s.iter().filter(|s| s.k == "read").count();
            denials += usize::from(!port.d.is_empty());
            hidden += usize::from(port.r.is_some());
            if port != *go && withholds_more(&port, go) {
                withheld += 1;
            } else if port != *go {
                differ.push(format!("{d:?} {:?}\n go   {go:?}\n rust {port:?}", v.sql));
            }
        }
    }
    assert!(differ.is_empty(), "{} differ, first: {:#?}", differ.len(), differ.iter().take(5).collect::<Vec<_>>());
    // The one difference allowed is rare: a statement it cannot read and that looks like it holds
    // a secret.
    assert!(withheld < vectors.len() / 10, "{withheld}");
    // The comparison means nothing if the corpus reaches no rule.
    assert!(reads > 500 && denials > 200 && hidden > 50, "{reads} {denials} {hidden}");
}
