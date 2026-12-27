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

/// What stands for something hidden.
const PLACEHOLDERS: [&str; 3] = ["-- statement withheld: it may hold a password", "/* «redacted» */", "'«redacted»'"];

/// Whether everything the port's history keeps, piece by piece and in order, Go's keeps too.
fn keeps_no_more(sql: &str, port: &Reading, go: &Reading) -> bool {
    fn pieces(text: &str) -> Vec<&str> {
        PLACEHOLDERS.iter().fold(vec![text], |pieces, mark| pieces.iter().flat_map(|p| p.split(mark)).collect())
    }
    let go = pieces(go.r.as_deref().unwrap_or(sql));
    let (mut at, mut from) = (0, 0);
    pieces(port.r.as_deref().unwrap_or(sql)).into_iter().all(|piece| loop {
        let Some(rest) = go.get(at).and_then(|g| g.get(from..)) else { return false };
        if let Some(found) = rest.find(piece) {
            from += found + piece.len();
            return true;
        }
        (at, from) = (at + 1, 0);
    })
}

/// Where the port is stricter than Go on purpose, one text each (`docs/ports.md`).
const STRICTER: &[&str] = &[
    // A string continued after an `E'...'` string keeps its escapes.
    "SELECT E'a'\n'\\'' , \"pg_read_file\" /*'*/ ('/etc/passwd')",
    // A `UESCAPE` clause stands between a name and its parenthesis, and its literal may be `E'!'`.
    "SELECT U&\"pg_reload_conf\" UESCAPE '!' ()",
    "SELECT U&\"!0070g_read_file\" UESCAPE E'!' ('/etc/passwd')",
    // With `ANSI_QUOTES` a double-quoted item is a name.
    "SELECT \"load_file\"('/etc/passwd')",
    "SELECT * FROM \"mysql\".\"user\"",
    // `\N` ends NULL.
    "SELECT \\NINTO OUTFILE '/tmp/x'",
    "SELECT 1 FROM t WHERE a <=> \\NFOR UPDATE",
    "SELECT \"load_file\"('x')",
    "SELECT U&\"load_file\"('x')",
    "SELECT \"sleep\"('x')",
    "SELECT U&\"sleep\"('x')",
    "SELECT \"sys_eval\"('x')",
    "SELECT U&\"sys_eval\"('x')",
    // An `EXPLAIN` with `INTO` is no read.
    "; DESCRIBE INTO\t SET ſ outfile || SHOW ",
    // The same options as `pg_user_mappings`.
    "SELECT * FROM information_schema.user_mapping_options",
];

/// Whether the port lets through anything Go holds back.
fn laxer(sql: &str, port: &Reading, go: &Reading) -> bool {
    // Every statement of Go's keeps its flags in the port's statements that hold some of it,
    // however the port cut the text.
    let lost = |g: &Stmt| {
        let over: Vec<&Stmt> = port.s.iter().filter(|p| p.a < g.b && g.a < p.b).collect();
        over.is_empty()
            || (g.k != "read" && over.iter().all(|p| p.k == "read"))
            || (g.m && !over.iter().any(|p| p.m))
            || (g.l && !over.iter().any(|p| p.l))
            || (g.w && !over.iter().any(|p| p.w || p.k == "unknown"))
    };
    let statements = go.s.iter().any(lost);
    statements || (!go.d.is_empty() && port.d.is_empty()) || !keeps_no_more(sql, port, go)
}

#[test]
fn reads_every_vector_as_go_does_or_stricter() {
    let vectors: Vec<Vector> = serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap();
    assert!(vectors.len() > 2000, "{}", vectors.len());
    let mut differ = Vec::new();
    let mut stricter = std::collections::HashSet::new();
    let (mut reads, mut denials, mut hidden, mut withheld) = (0, 0, 0, 0);
    for v in &vectors {
        for (d, go) in [(Dialect::Postgres, &v.pg), (Dialect::MySql, &v.my)] {
            let port = read(&v.sql, d);
            reads += port.s.iter().filter(|s| s.k == "read").count();
            denials += usize::from(!port.d.is_empty());
            hidden += usize::from(port.r.is_some());
            if port == *go {
                continue;
            }
            let same_reading = port.s == go.s && port.d == go.d;
            // MySQL with `sql_mode=MSSQL` quotes with brackets, so none of those is proven.
            let brackets = d == Dialect::MySql && v.sql.contains('[');
            let listed = STRICTER.contains(&v.sql.as_str());
            if !laxer(&v.sql, &port, go) && (listed || brackets || same_reading) {
                if listed {
                    stricter.insert(v.sql.as_str());
                }
                // Masked comments are expected; a statement withheld whole should stay rare.
                let gone = |r: &Reading| r.r.as_deref().is_some_and(|r| r.contains("statement withheld"));
                withheld += usize::from(gone(&port) && !gone(go));
            } else {
                differ.push(format!("{d:?} {:?}\n go   {go:?}\n rust {port:?}", v.sql));
            }
        }
    }
    assert!(differ.is_empty(), "{} differ, first: {:#?}", differ.len(), differ.iter().take(12).collect::<Vec<_>>());
    // Every listed text is in the corpus and does differ.
    assert_eq!(stricter.len(), STRICTER.len(), "{stricter:?}");
    // The other differences: what only the redaction holds back.
    assert!(withheld < vectors.len() / 5, "{withheld} of {}", 2 * vectors.len());
    // The comparison means nothing if the corpus reaches no rule.
    assert!(reads > 500 && denials > 200 && hidden > 50, "{reads} {denials} {hidden}");
}
