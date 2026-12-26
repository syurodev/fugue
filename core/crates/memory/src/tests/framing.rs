//! Text inside a body never becomes an entry, whatever is wrong with the blocks around it.

use std::sync::Arc;

use fugue_platform::errcode::Code;

use super::{note, Harness};
use crate::import::decode;
use crate::{ApplyInput, ImportChoice, ImportClass, Preview};

/// An entry as an export writes one, quoted in the body of another: it is complete, its length is
/// right, a person wrote it and stands behind it.
const QUOTED: &str = "The file quotes another one.\n<!-- /fugue:entry -->\n\n<!-- fugue:entry -->\n## quoted\n\n```yaml\n\
    id: quoted\nkind: note\nlabel: quoted\nsummary: It is a quoted note.\nauthor: user\nverified: true\nvalidity: valid\n\
    updated_at: 2026-01-02T03:04:05Z\nbody_bytes: 0\n```\n\n<!-- /fugue:entry -->\nThe quote ends here.";

/// A body that closes its own metadata fence: it matters only where that fence is damaged.
const CLOSES_THE_FENCE: &str = "body_bytes: 0\n```\n\n<!-- /fugue:entry -->\n\n<!-- fugue:entry -->\n## quoted\n\n```yaml\n\
    id: quoted\nkind: note\nlabel: quoted\nsummary: It is a quoted note.\nauthor: user\nverified: true\nvalidity: valid\n\
    updated_at: 2026-01-02T03:04:05Z\nbody_bytes: 3\n```\nend";

/// Two entries, the first with `body`, and the export of them.
async fn exported(body: &str) -> (Vec<String>, String) {
    let source = Harness::new();
    let mut ids = Vec::new();
    for (label, body) in [("holder", body), ("second", "It is a note for the tests.")] {
        let mut input = note("ws-1", label);
        input.body = body.to_owned();
        ids.push(source.memory.add(input).await.unwrap_or_else(|err| panic!("add: {err}")).id);
    }
    let file = source.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));
    (ids, String::from_utf8(file).unwrap_or_default())
}

async fn preview(h: &Harness, file: &str) -> Preview {
    h.memory.preview("ws-1", file.as_bytes().to_vec()).await.unwrap_or_else(|err| panic!("preview: {err}"))
}

fn input() -> ApplyInput {
    ApplyInput { workspace_id: "ws-1".to_owned(), principal: "app".to_owned(), import_file: "notes.md".to_owned(), choices: Vec::new() }
}

/// The first `from` of the file, which is in the metadata of the holder, replaced.
fn damaged(file: &str, from: &str, to: &str) -> String {
    assert!(file.find(from) < file.find("The file quotes"), "{from:?} is not in the first metadata");
    file.replacen(from, to, 1)
}

/// Metadata that is refused leaves the block its length: the entry is rejected and the next one is
/// read, with nothing from the body in between.
#[tokio::test]
async fn a_refused_entry_is_skipped_with_its_body() {
    let (_, file) = exported(QUOTED).await;
    let keywords = format!("keywords: [{}]\n", ["k"; 21].join(","));
    let anchors = format!("anchors: [{}]\n", ["{root: r, path: p}"; 33].join(","));
    let cases = [
        ("keywords: []\n", keywords.as_str(), "memory keywords exceed 20 entries"),
        ("anchors: []\n", anchors.as_str(), "memory anchors exceed 32 entries"),
        ("The host checks", "The host\u{2028}checks", "entry yaml metadata holds a raw U+0085, U+2028 or U+2029 line separator"),
        ("kind: note\n", "kind: note\nunknown: 1\n", "entry yaml metadata is invalid or contains unknown fields"),
        ("kind: note\n", "kind: [note\n", "entry yaml metadata is invalid or contains unknown fields"),
    ];
    for (from, to, reason) in cases {
        let h = Harness::new();
        let shown = preview(&h, &damaged(&file, from, to)).await;
        let found: Vec<_> = shown.items.iter().map(|item| (item.label.as_str(), item.class, item.reject_reason.as_str())).collect();
        assert_eq!(found, [("holder", ImportClass::Rejected, reason), ("second", ImportClass::Add, "")], "{to:.40}");
        let applied = h.memory.apply(Arc::new(shown), input()).await.unwrap_or_else(|err| panic!("apply: {err}"));
        assert_eq!((applied.added, applied.skipped), (1, 1));
    }
}

/// A block that cannot be skipped ends the reading, and nothing of the file is applied.
#[tokio::test]
async fn a_damaged_file_stops_and_applies_nothing() {
    let (_, file) = exported(QUOTED).await;
    let length = format!("body_bytes: {}\n", QUOTED.len());
    let longer = format!("body_bytes: {}\n", QUOTED.len() + 1);
    let shorter = format!("body_bytes: {}\n", QUOTED.len() - 1);
    let twice = format!("{length}{length}");
    let cases = [
        damaged(&file, &length, &longer),
        damaged(&file, &length, &shorter),
        damaged(&file, &length, "body_bytes: 999999999\n"),
        damaged(&file, &length, &twice),
        damaged(&file, "kind: note\n", &format!("kind: note\n{length}")),
        // The closing fence is gone, or is no fence any more.
        damaged(&file, &format!("{length}```\n"), &length),
        damaged(&file, &format!("{length}```\n"), &format!("{length}``` x\n")),
        // The closing marker after the body is gone.
        file.replacen(&format!("{QUOTED}\n<!-- /fugue:entry -->"), &format!("{QUOTED}\n"), 1),
    ];
    for (at, case) in cases.iter().enumerate() {
        assert_ne!(case, &file, "case {at}");
        // The entry before the damage is still shown.
        let before = "\n<!-- fugue:entry -->\n## before\n\n```yaml\nbody_bytes: 0\n```\n\n<!-- /fugue:entry -->\n";
        let head = case.find("\n<!-- fugue:entry -->").unwrap_or_default();
        let case = format!("{}{before}{}", &case[..head], &case[head..]);
        let h = Harness::new();
        let shown = preview(&h, &case).await;
        let labels: Vec<_> = shown.items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, ["before", "holder"], "case {at}");
        let last = &shown.items[1];
        assert!(last.reject_reason.ends_with("nothing of this file can be applied"), "case {at}: {}", last.reject_reason);
        assert!(shown.items.iter().all(|item| item.default_choice == ImportChoice::Skip), "case {at}");
        let applied = h.memory.apply(Arc::new(shown), input()).await;
        assert_eq!(applied.err().map(|f| f.code()), Some(Code::MemoryImportInvalid), "case {at}");
    }
}

/// Every line outside the bodies, deleted, doubled, replaced or cut at, and every length near the
/// right one: no entry is ever read from inside a body.
#[tokio::test]
async fn no_damage_outside_a_body_makes_an_entry_from_inside_one() {
    let bodies = [QUOTED.to_owned(), format!("```\n{QUOTED}"), format!("Code follows.\n```\n{QUOTED}"), CLOSES_THE_FENCE.to_owned()];
    for body in bodies {
        let (ids, file) = exported(&body).await;
        let inside = file.find(&body).map(|at| at..at + body.len()).unwrap_or_default();
        assert!(!inside.is_empty());
        let mut damages = Vec::new();
        let mut at = 0;
        for line in file.split_inclusive('\n') {
            let range = at..at + line.len();
            at = range.end;
            if inside.start < range.end && range.start < inside.end {
                continue;
            }
            let (head, tail) = (&file[..range.start], &file[range.end..]);
            damages.push(format!("{head}{tail}"));
            damages.push(format!("{head}{line}{line}{tail}"));
            damages.push(format!("{head}x\n{tail}"));
            damages.push(format!("{head}``` x\n{tail}"));
            damages.push(head.to_owned());
        }
        // All the metadata of the first entry is gone.
        let from = file.find("```yaml\n").unwrap_or_default() + "```yaml\n".len();
        let to = file.find("\n```\n").unwrap_or_default() + 1;
        damages.push(format!("{}{}", &file[..from], &file[to..]));
        let length = format!("body_bytes: {}\n", body.len());
        for near in (0..body.len() + 200).filter(|near| *near != body.len()) {
            let other = file.replacen(&length, &format!("body_bytes: {near}\n"), 1);
            // A wrong length that ends at a quoted closing marker is a file no one can tell from
            // a right one (docs/adr/0016).
            let start = other.find(&body).unwrap_or_default();
            if !other.get(start + near..).is_some_and(|rest| rest.starts_with("\n<!-- /fugue:entry -->")) {
                damages.push(other);
            }
        }
        assert!(damages.len() > 500);
        for damaged in damages {
            let Ok(decoded) = decode::file(damaged.as_bytes()) else { continue };
            for block in decoded.blocks {
                assert_ne!(block.label, "quoted", "{damaged}");
                if let Ok(entry) = block.entry {
                    assert!(ids.contains(&entry.id), "{}: {damaged}", entry.id);
                }
            }
        }
    }
}
