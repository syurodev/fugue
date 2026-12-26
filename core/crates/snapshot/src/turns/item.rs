//! The `turn_diff` item of a turn: counts in its metadata, the file list in its sealed content.

use fugue_transcript::{TurnDiffContent, TurnDiffFile, TurnDiffMetadata, TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL, TURN_DIFF_UNAVAILABLE};

use crate::diff::{Change, ChangeKind};

/// The most files one item lists; its counts cover every change.
pub const MAX_DIFF_FILES: usize = 2000;
/// The most the list may take once encoded. The item's content has a limit of 1 MiB, and a list
/// over it is lost whole; this leaves room for what masking adds.
const MAX_LIST_BYTES: usize = 512 << 10;
/// What one entry takes beside its path: the field names, the verb and two counts.
const ENTRY_BYTES: usize = 96;

/// What `path` takes in JSON, where a byte may become an escape of six.
fn encoded(path: &str) -> usize {
    let escaped = |c: char| match c {
        '"' | '\\' => 2,
        '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => 6,
        c if c < ' ' => 6,
        c => c.len_utf8(),
    };
    ENTRY_BYTES + path.chars().map(escaped).sum::<usize>()
}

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

/// How many of each of `sizes` fit in `room`: an even share each, and what a small one does not
/// use goes to the others.
pub(crate) fn shares(sizes: &[usize], room: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|at| sizes[*at]);
    let mut out = vec![0; sizes.len()];
    let mut left = room;
    for (done, at) in order.into_iter().enumerate() {
        out[at] = sizes[at].min(left / (sizes.len() - done));
        left -= out[at];
    }
    out
}

/// The changes of several directories as one list whose first [`MAX_DIFF_FILES`] are a fair share
/// of each, so the item does not list the first directory only.
pub(crate) fn shared_fairly(groups: Vec<Vec<Change>>) -> Vec<Change> {
    let sizes: Vec<usize> = groups.iter().map(Vec::len).collect();
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    for (mut group, share) in groups.into_iter().zip(shares(&sizes, MAX_DIFF_FILES)) {
        rest.extend(group.split_off(share));
        first.append(&mut group);
    }
    first.append(&mut rest);
    first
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
    let mut room = MAX_LIST_BYTES;
    let files: Vec<TurnDiffFile> = changes
        .iter()
        .take(MAX_DIFF_FILES)
        .map(|c| TurnDiffFile { path: c.path_text(), change: verb(c.kind).to_owned(), added: c.added, removed: c.removed })
        .take_while(|file| match room.checked_sub(encoded(&file.path)) {
            Some(left) => {
                room = left;
                true
            }
            None => false,
        })
        .collect();
    let skipped = skipped + changes.len() - files.len();
    if skipped > 0 {
        TURN_DIFF_PARTIAL.clone_into(&mut metadata.status);
    }
    let content =
        (!files.is_empty() || skipped > 0).then(|| TurnDiffContent { files, skipped: i64::try_from(skipped).unwrap_or(i64::MAX) });
    (metadata, content)
}
