//! The `turn_diff` item of a turn: counts in its metadata, the file list in its sealed content.

use fugue_transcript::{TurnDiffContent, TurnDiffFile, TurnDiffMetadata, TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL, TURN_DIFF_UNAVAILABLE};

use crate::diff::{Change, ChangeKind};

/// The most files one item lists; its counts cover every change.
pub const MAX_DIFF_FILES: usize = 2000;

/// The metadata of a turn whose changes could not be read.
pub(crate) fn unavailable() -> TurnDiffMetadata {
    TurnDiffMetadata { status: TURN_DIFF_UNAVAILABLE.to_owned(), ..counts() }
}

fn counts() -> TurnDiffMetadata {
    TurnDiffMetadata {
        status: TURN_DIFF_COMPLETE.to_owned(),
        files_added: 0,
        files_modified: 0,
        files_deleted: 0,
        files_renamed: 0,
        lines_added: 0,
        lines_removed: 0,
        overlapped: false,
    }
}

fn verb(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "add",
        ChangeKind::Modified => "modify",
        ChangeKind::Deleted => "delete",
    }
}

/// The item of `changes`. `skipped` counts what the snapshots left out; whatever is left out makes
/// the item partial. There is no content when there is nothing to list.
pub fn turn_diff_item(changes: &[Change], skipped: usize) -> (TurnDiffMetadata, Option<TurnDiffContent>) {
    let mut metadata = counts();
    for change in changes {
        match change.kind {
            ChangeKind::Added => metadata.files_added += 1,
            ChangeKind::Modified => metadata.files_modified += 1,
            ChangeKind::Deleted => metadata.files_deleted += 1,
        }
        metadata.lines_added += change.added.max(0);
        metadata.lines_removed += change.removed.max(0);
    }
    let files: Vec<TurnDiffFile> = changes
        .iter()
        .take(MAX_DIFF_FILES)
        .map(|c| TurnDiffFile { path: c.path_text(), change: verb(c.kind).to_owned(), added: c.added, removed: c.removed })
        .collect();
    let skipped = skipped + changes.len() - files.len();
    if skipped > 0 {
        TURN_DIFF_PARTIAL.clone_into(&mut metadata.status);
    }
    let content =
        (!files.is_empty() || skipped > 0).then(|| TurnDiffContent { files, skipped: i64::try_from(skipped).unwrap_or(i64::MAX) });
    (metadata, content)
}
