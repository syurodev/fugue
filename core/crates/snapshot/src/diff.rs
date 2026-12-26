//! The difference of two trees, file by file, with line counts: one `git diff-tree` with no rename
//! detection, no external diff and no text conversion.

use std::collections::HashMap;

use crate::error::{self, Result};
use crate::git::Lease;
use crate::repo::{Context, Repo};
use crate::text::go_lossy;

/// How a path changed between two trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

impl ChangeKind {
    /// The wire name of the Go host's snapshot package.
    #[cfg(test)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
        }
    }
}

/// One path's difference. `added` and `removed` are -1 for a binary file.
#[derive(Clone, PartialEq, Eq)]
pub struct Change {
    /// The path below the root, as git names it.
    pub path: Vec<u8>,
    pub kind: ChangeKind,
    pub mode: String,
    pub added: i64,
    pub removed: i64,
}

impl Change {
    /// Whether git counted no lines.
    pub fn binary(&self) -> bool {
        self.added < 0 || self.removed < 0
    }

    /// The path as the transcript records it.
    pub fn path_text(&self) -> String {
        go_lossy(&self.path)
    }
}

impl std::fmt::Debug for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Change")
            .field("kind", &self.kind)
            .field("added", &self.added)
            .field("removed", &self.removed)
            .finish_non_exhaustive()
    }
}

/// The bound of the output of one diff: far above what two trees within the file ceiling give.
const MAX_OUTPUT: usize = 256 << 20;

fn unreadable() -> error::Error {
    error::internal("unreadable git diff output")
}

/// Reads `diff-tree -r -z --raw --numstat`: every raw record first (a header that starts with `:`,
/// then the path), then one `added TAB removed TAB path` record for each.
pub(crate) fn parse(raw: &[u8]) -> Result<Vec<Change>> {
    let mut records = raw.split(|b| *b == 0).filter(|record| !record.is_empty()).peekable();
    let mut changes: Vec<Change> = Vec::new();
    while let Some(header) = records.next_if(|record| record.starts_with(b":")) {
        let path = records.next().ok_or_else(unreadable)?;
        let header = std::str::from_utf8(&header[1..]).map_err(|_| unreadable())?;
        let [old_mode, new_mode, _, _, status] = header.split_ascii_whitespace().collect::<Vec<_>>()[..] else {
            return Err(unreadable());
        };
        let (kind, mode) = match status.as_bytes().first() {
            Some(b'A') => (ChangeKind::Added, new_mode),
            Some(b'D') => (ChangeKind::Deleted, old_mode),
            _ => (ChangeKind::Modified, new_mode),
        };
        changes.push(Change { path: path.to_vec(), kind, mode: mode.to_owned(), added: -1, removed: -1 });
    }
    let mut index = HashMap::new();
    for (at, record) in records.enumerate() {
        let mut fields = record.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) = (fields.next(), fields.next(), fields.next()) else { return Err(unreadable()) };
        // Git lists both in one order; anything else is looked up.
        let found = match changes.get(at) {
            Some(change) if change.path == path => Some(at),
            _ => {
                if index.is_empty() {
                    index = changes.iter().enumerate().map(|(i, change)| (change.path.clone(), i)).collect();
                }
                index.get(path).copied()
            }
        };
        let Some(change) = found.and_then(|i| changes.get_mut(i)) else { continue };
        if added == b"-" || removed == b"-" {
            continue;
        }
        let number = |raw: &[u8]| std::str::from_utf8(raw).ok().and_then(|text| text.parse().ok()).ok_or_else(unreadable);
        (change.added, change.removed) = (number(added)?, number(removed)?);
    }
    Ok(changes)
}

impl Repo {
    /// The changes from `from` to `to`.
    pub(crate) async fn diff(&self, context: &Context, lease: &Lease, from: &str, to: &str) -> Result<Vec<Change>> {
        if from.is_empty() || to.is_empty() {
            return Err(error::invalid("a tree hash is missing"));
        }
        if from == to {
            return Ok(Vec::new());
        }
        let args = ["-r", "-z", "--no-renames", "--no-ext-diff", "--no-textconv", "--raw", "--numstat", from, to];
        let raw = self.judge(context.git.run(self.target(lease), "diff-tree", &args, None, MAX_OUTPUT).await)?;
        self.judge(parse(&raw))
    }
}
