//! What an export writes is read back as written, or its entry is refused: no text is changed on
//! the way.

use crate::entry::{Anchor, Author, Kind, Provenance, Validity};
use crate::export::encode;
use crate::import::decode;
use crate::sql::EntryRow;
use crate::Time;

/// Every text of up to `length` characters that YAML cares about.
fn texts(length: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut from = 0;
    for _ in 0..length {
        let to = all.len();
        for at in from..to {
            for c in [' ', '\n', '\t', '\r', 'a', '#', '-', ':'] {
                all.push(format!("{}{c}", all[at]));
            }
        }
        from = to;
    }
    all
}

fn row(text: &str) -> EntryRow {
    EntryRow {
        id: "mem-1".to_owned(),
        workspace_id: "ws-1".to_owned(),
        kind: Kind::Note,
        label: text.to_owned(),
        summary: text.to_owned(),
        body: text.to_owned(),
        keywords: vec![text.to_owned(), "after".to_owned()],
        anchors: Vec::new(),
        author: Author::User,
        verified: true,
        validity: Validity::Valid,
        invalid_reason: text.to_owned(),
        superseded_by: String::new(),
        provenance: Provenance::default(),
        revision: 1,
        updated_at: 0,
    }
}

#[test]
fn a_text_of_an_export_is_read_back_as_written_or_refused() {
    let (mut read, mut refused) = (0, 0);
    for text in texts(4) {
        // Alone as a keyword, and alone as each name of an anchor.
        let mut rows = vec![row(&text)];
        let mut anchored = row("plain");
        anchored.anchors = vec![Anchor { root_name: format!("{text}r"), rel_path: format!("{text}p"), content_hash: text.clone() }];
        rows.push(anchored);
        for row in rows {
            let file = encode("w", Time::default(), std::slice::from_ref(&row)).unwrap_or_else(|err| panic!("encode: {err}"));
            let decoded = decode::file(&file).unwrap_or_else(|err| panic!("{text:?}: {err}"));
            let block = decoded.blocks.into_iter().next().unwrap_or_else(|| panic!("{text:?}: no block"));
            // The one form that cannot be carried: a list item that starts with a blank line.
            let carried = !(text.contains('\n') && text.starts_with([' ', '\n']));
            match block.entry {
                Ok(entry) => {
                    read += 1;
                    let names = |anchors: &[Anchor]| -> Vec<[String; 3]> {
                        anchors.iter().map(|a| [a.root_name.clone(), a.rel_path.clone(), a.content_hash.clone()]).collect()
                    };
                    assert_eq!((entry.keywords, names(&entry.anchors)), (row.keywords, names(&row.anchors)), "{text:?}");
                    assert_eq!((entry.label, entry.summary, entry.body), (row.label, row.summary, row.body), "{text:?}");
                    assert_eq!(entry.invalid_reason, row.invalid_reason, "{text:?}");
                }
                Err(reason) => {
                    refused += 1;
                    assert!(!carried, "{text:?}: {reason}");
                }
            }
        }
    }
    assert!(read > 5_000 && refused > 500, "{read} read, {refused} refused");
}
