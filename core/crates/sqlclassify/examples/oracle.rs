//! The Rust side of the differential fuzz `FuzzRustParity` of `internal/database/classify`:
//! reads `<dialect byte><u32 little-endian length><sql>` records on stdin and answers each with
//! one JSON line in the form of the parity vectors.

use std::io::{Read, Write};

use fugue_sqlclassify::{denied, redact, split, Dialect};
use serde_json::json;

fn main() -> std::io::Result<()> {
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut head = [0u8; 5];
    while input.read_exact(&mut head).is_ok() {
        let [dialect, len @ ..] = head;
        let mut sql = vec![0; u32::from_le_bytes(len) as usize];
        input.read_exact(&mut sql)?;
        let d = if dialect == 1 { Dialect::MySql } else { Dialect::Postgres };
        let sql = String::from_utf8_lossy(&sql);
        let statements: Vec<_> = split(&sql, d)
            .into_iter()
            .map(|s| {
                json!({"a": s.start, "b": s.end, "k": s.kind.as_str(), "v": s.verb, "w": s.no_where,
                    "p": s.parenthesized, "m": s.mutating(), "l": s.alters_session()})
            })
            .collect();
        let redacted = match redact(&sql, d, &|s| s.contains("AKIAABCDEFGHIJKLMNOP")) {
            std::borrow::Cow::Owned(out) => Some(out),
            std::borrow::Cow::Borrowed(_) => None,
        };
        writeln!(output, "{}", json!({"s": statements, "d": denied(&sql, d).unwrap_or_default(), "r": redacted}))?;
        output.flush()?;
    }
    Ok(())
}
