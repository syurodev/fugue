//! The vectors `internal/snapshot/rust_parity_linux_test.go` writes: the same steps on a work tree
//! give the same trees, skips, changes and added lines as the Go host, byte for byte.

use std::path::Path;

use base64::Engine as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{chmod, path_of, write_bytes, Fixture};
use crate::added::{AddedLine, AddedScan};

fn bytes<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    let text = Option::<String>::deserialize(from)?.unwrap_or_default();
    base64::engine::general_purpose::STANDARD.decode(text).map_err(serde::de::Error::custom)
}

#[derive(Deserialize)]
struct Op {
    op: String,
    #[serde(deserialize_with = "bytes")]
    path: Vec<u8>,
    #[serde(default, deserialize_with = "bytes")]
    data: Vec<u8>,
    #[serde(default)]
    count: usize,
}

#[derive(Deserialize, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Skipped {
    #[serde(deserialize_with = "bytes")]
    path: Vec<u8>,
    reason: String,
    bytes: u64,
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
struct Changed {
    #[serde(deserialize_with = "bytes")]
    path: Vec<u8>,
    kind: String,
    mode: String,
    added: i64,
    removed: i64,
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
struct Line {
    #[serde(deserialize_with = "bytes")]
    path: Vec<u8>,
    number: u64,
    #[serde(default, deserialize_with = "bytes")]
    text: Vec<u8>,
    len: usize,
    #[serde(default)]
    sum: String,
}

#[derive(Deserialize)]
struct Step {
    ops: Option<Vec<Op>>,
    tree: String,
    skipped: Vec<Skipped>,
    changes: Vec<Changed>,
    lines: Vec<Line>,
    bytes: u64,
    binary: u64,
    truncated: bool,
}

#[derive(Deserialize)]
struct Scenario {
    name: String,
    steps: Vec<Step>,
}

fn apply(root: &Path, op: &Op) {
    let full = path_of(root, &op.path);
    match op.op.as_str() {
        "many" => {
            for i in 0..op.count {
                let mut name = op.path.clone();
                name.extend_from_slice(format!("/d{}/f{i}", i % 7).as_bytes());
                let mut data = op.data.clone();
                data.extend_from_slice(format!(" {i}\n").as_bytes());
                write_bytes(root, &name, &data);
            }
        }
        "write" => write_bytes(root, &op.path, &op.data),
        "fill" => write_bytes(root, &op.path, &vec![b'a'; op.count]),
        "line" => {
            let mut data = vec![b'x'; op.count];
            data.push(b'\n');
            write_bytes(root, &op.path, &data);
        }
        "delete" => {
            if std::fs::remove_dir_all(&full).is_err() {
                let _ = std::fs::remove_file(&full);
            }
        }
        "exec" => chmod(&full, 0o700),
        "link" => std::os::unix::fs::symlink(path_of(Path::new(""), &op.data), full).unwrap(),
        "repo" => {
            std::fs::create_dir_all(&full).unwrap();
            super::git(&full, &["init", "-q", "--template="]);
        }
        other => panic!("unknown op {other}"),
    }
}

fn line(added: &AddedLine<'_>) -> Line {
    let (text, sum) = if added.text.len() <= 256 {
        (added.text.to_vec(), String::new())
    } else {
        (Vec::new(), Sha256::digest(added.text).iter().map(|b| format!("{b:02x}")).collect())
    };
    Line { path: added.path.to_vec(), number: added.number, text, len: added.text.len(), sum }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_go_host_and_this_one_see_the_same_changes() {
    let scenarios: Vec<Scenario> = serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap();
    assert!(scenarios.len() >= 8);
    for scenario in scenarios {
        let fx = Fixture::new();
        let engine = fx.engine().await;
        let mut previous = String::new();
        for (at, step) in scenario.steps.iter().enumerate() {
            let name = format!("{} step {at}", scenario.name);
            for op in step.ops.iter().flatten() {
                apply(&fx.tree, op);
            }
            let taken = engine.snap().await;
            assert_eq!(taken.tree, step.tree, "tree of {name}");
            let mut skipped: Vec<Skipped> = taken
                .skipped
                .iter()
                .map(|s| Skipped { path: s.path.clone(), reason: s.reason.as_str().to_owned(), bytes: s.bytes })
                .collect();
            skipped.sort();
            assert_eq!(skipped, step.skipped, "skips of {name}");
            if previous.is_empty() {
                previous = taken.tree;
                continue;
            }
            let changes: Vec<Changed> = engine
                .diff(&previous, &taken.tree)
                .await
                .into_iter()
                .map(|c| Changed { path: c.path, kind: c.kind.as_str().to_owned(), mode: c.mode, added: c.added, removed: c.removed })
                .collect();
            assert_eq!(changes, step.changes, "changes of {name}");
            let (mut lines, mut scan) = (Vec::new(), AddedScan::default());
            {
                let lease = engine.repo.lock().await.unwrap();
                let mut visit = |added: AddedLine<'_>| lines.push(line(&added));
                let repo = &engine.repo;
                repo.added_lines(&engine.context, &lease, &previous, &taken.tree, 20 << 20, &mut scan, &mut visit).await.unwrap();
            }
            assert_eq!(lines, step.lines, "added lines of {name}");
            assert_eq!(scan, AddedScan { bytes: step.bytes, binary: step.binary, truncated: step.truncated }, "scan of {name}");
            previous = taken.tree;
        }
    }
}
