//! The vectors `internal/app/rust_turn_parity_test.go` writes: the `turn_diff` item, the masked
//! secret notice, the turn baselines and the overlap registry.

use std::collections::HashMap;
use std::path::Path;

use base64::Engine as _;
use fugue_secrets::Kind;
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::added::{AddedLine, AddedScan};
use crate::blobs::Blob;
use crate::diff::{Change, ChangeKind};
use crate::text::go_lossy;
use crate::turns::internals::{candidates, mask_value, records, Collector};
use crate::turns::{turn_diff_item, Baselines, Overlaps};

fn bytes<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    let text = Option::<String>::deserialize(from)?.unwrap_or_default();
    base64::engine::general_purpose::STANDARD.decode(text).map_err(serde::de::Error::custom)
}

/// Go writes an empty list as `null`.
fn list<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Vec<T>, D::Error> {
    Option::<Vec<T>>::deserialize(from).map(Option::unwrap_or_default)
}

#[derive(Deserialize)]
struct Changed {
    #[serde(deserialize_with = "bytes")]
    path: Vec<u8>,
    kind: String,
    added: i64,
    removed: i64,
}

fn changes(from: &[Changed]) -> Vec<Change> {
    let kind = |name: &str| match name {
        "added" => ChangeKind::Added,
        "modified" => ChangeKind::Modified,
        "deleted" => ChangeKind::Deleted,
        other => panic!("unknown kind {other}"),
    };
    from.iter()
        .map(|c| Change { path: c.path.clone(), kind: kind(&c.kind), mode: String::new(), added: c.added, removed: c.removed })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Metadata {
    status: String,
    files_added: i64,
    files_modified: i64,
    files_deleted: i64,
    files_renamed: i64,
    lines_added: i64,
    lines_removed: i64,
    overlapped: bool,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(rename_all = "PascalCase")]
struct File {
    path: String,
    change: String,
    added: i64,
    removed: i64,
}

#[derive(Deserialize)]
struct Item {
    #[serde(deserialize_with = "list")]
    changes: Vec<Changed>,
    extra: usize,
    skipped: usize,
    metadata: Metadata,
    files: usize,
    listed: Vec<File>,
    left: i64,
    content: bool,
}

#[derive(Deserialize)]
struct Mask {
    kind: String,
    /// Code points, so that no made-up value reads as a key in the file.
    value: Vec<u32>,
    mask: String,
}

#[derive(Deserialize)]
struct Line {
    path: String,
    number: u64,
    #[serde(deserialize_with = "bytes")]
    text: Vec<u8>,
}

#[derive(Deserialize)]
struct Notice {
    lines: Vec<Line>,
    repeat: usize,
    binary: u64,
    truncated: bool,
    failed: bool,
    findings: i64,
    files: i64,
    incomplete: bool,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlobVector {
    size: usize,
    #[serde(deserialize_with = "bytes")]
    content: Vec<u8>,
    too_large: bool,
    missing: bool,
}

#[derive(Deserialize)]
struct Turn {
    turn: String,
    #[serde(deserialize_with = "list")]
    changes: Vec<Changed>,
    blobs: Option<HashMap<String, BlobVector>>,
}

#[derive(Deserialize)]
struct View {
    path: String,
    status: String,
    turn: String,
    #[serde(deserialize_with = "bytes")]
    content: Vec<u8>,
    existed: bool,
}

#[derive(Deserialize)]
struct Baseline {
    steps: Vec<Turn>,
    views: Vec<View>,
}

#[derive(Deserialize)]
struct Overlap {
    op: String,
    dir: String,
    session: String,
    turn: String,
    met: bool,
    open: usize,
}

#[derive(Deserialize)]
struct Vectors {
    items: Vec<Item>,
    masks: Vec<Mask>,
    notices: Vec<Notice>,
    baselines: Vec<Baseline>,
    overlaps: Vec<Overlap>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/turns.json")).unwrap()
}

#[test]
fn the_turn_diff_item_is_the_go_hosts() {
    let items = vectors().items;
    assert!(items.len() >= 6);
    for (at, want) in items.into_iter().enumerate() {
        let mut all = changes(&want.changes);
        all.extend((0..want.extra).map(|n| Change {
            path: format!("g/{n}").into_bytes(),
            kind: ChangeKind::Added,
            mode: String::new(),
            added: 1,
            removed: 0,
        }));
        let (got, content) = turn_diff_item(&all, want.skipped);
        let m = want.metadata;
        assert_eq!(got.status, m.status, "item {at}");
        assert_eq!(
            [got.files_added, got.files_modified, got.files_deleted, got.files_renamed, got.lines_added, got.lines_removed],
            [m.files_added, m.files_modified, m.files_deleted, m.files_renamed, m.lines_added, m.lines_removed],
            "counts of item {at}"
        );
        assert_eq!(got.overlapped, m.overlapped);
        assert_eq!(content.is_some(), want.content, "content of item {at}");
        let Some(content) = content else { continue };
        assert_eq!((content.files.len(), content.skipped), (want.files, want.left), "item {at}");
        let listed: Vec<File> = content
            .files
            .into_iter()
            .take(8)
            .map(|f| File { path: f.path, change: f.change, added: f.added, removed: f.removed })
            .collect();
        assert_eq!(listed, want.listed, "files of item {at}");
    }
}

#[test]
fn masked_values_are_the_go_hosts() {
    for want in vectors().masks {
        let kind = if want.kind == "private-key" { Kind::PrivateKey } else { Kind::Assigned };
        assert_eq!(kind.as_str(), want.kind);
        let value: String = want.value.into_iter().map(|point| char::from_u32(point).unwrap()).collect();
        assert_eq!(mask_value(kind, &value), want.mask);
    }
}

#[test]
fn the_secret_notice_is_the_go_hosts() {
    let mut reported = 0;
    for (at, want) in vectors().notices.into_iter().enumerate() {
        let mut collector = Collector::default();
        let last = want.lines.len() - 1;
        for line in want.lines.iter().chain(std::iter::repeat_n(&want.lines[last], want.repeat)) {
            collector.visit(&line.path, &AddedLine { path: line.path.as_bytes(), number: line.number, text: &line.text });
        }
        let got =
            collector.notice(AddedScan { bytes: 0, binary: want.binary, truncated: want.truncated, ..AddedScan::default() }, want.failed);
        assert_eq!(got.is_some(), want.findings > 0, "notice {at}");
        let Some((metadata, content)) = got else { continue };
        reported += 1;
        assert_eq!(content.text, want.text, "text of notice {at}");
        assert_eq!((metadata.findings, metadata.files, metadata.scan_incomplete), (want.findings, want.files, want.incomplete));
        assert_eq!((metadata.level.as_str(), metadata.code.as_str()), ("warning", "possible_secret"));
    }
    assert!(reported >= 3);
}

#[test]
fn baselines_are_the_go_hosts() {
    for (at, scenario) in vectors().baselines.into_iter().enumerate() {
        let held = Baselines::default();
        for step in &scenario.steps {
            let all = changes(&step.changes);
            let kept: Vec<&Change> = candidates(&all).collect();
            let blobs: HashMap<Vec<u8>, Blob> = step
                .blobs
                .iter()
                .flatten()
                .map(|(name, blob)| {
                    let content = if blob.size > 0 { vec![b'a'; blob.size] } else { blob.content.clone() };
                    let value = match (blob.missing, blob.too_large) {
                        (true, _) => Blob::Missing,
                        (_, true) => Blob::TooLarge,
                        _ => Blob::Content(Zeroizing::new(content)),
                    };
                    (name.clone().into_bytes(), value)
                })
                .collect();
            let entries = records(&step.turn, &kept, &blobs);
            held.put("s", entries.into_iter().map(|(path, entry)| (Path::new("/w").join(go_lossy(&path)), entry)).collect(), |_| true);
        }
        for want in &scenario.views {
            let got = held.view("s", &Path::new("/w").join(&want.path));
            let mut content = got.content.clone().into_bytes();
            if content.len() > 256 {
                content = format!("{} bytes", content.len()).into_bytes();
            }
            assert_eq!(
                (got.status.as_str(), got.turn_id.as_str(), got.file_existed),
                (want.status.as_str(), want.turn.as_str(), want.existed),
                "{} of scenario {at}",
                want.path
            );
            assert_eq!(content, want.content, "content of {} in scenario {at}", want.path);
        }
    }
}

#[test]
fn overlapping_turns_are_the_go_hosts() {
    let registry = Overlaps::default();
    for (at, want) in vectors().overlaps.into_iter().enumerate() {
        let met = match want.op.as_str() {
            "begin" => {
                registry.begin(&[Path::new(&want.dir)], &want.session, &want.turn);
                false
            }
            "end" => registry.end(&want.session, &want.turn),
            "endSession" => {
                registry.end_session(&want.session);
                false
            }
            other => panic!("unknown op {other}"),
        };
        assert_eq!((met, registry.open_count()), (want.met, want.open), "step {at}");
    }
}
