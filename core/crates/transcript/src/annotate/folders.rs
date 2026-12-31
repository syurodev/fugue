//! The folders a message names: where a bare file name of the same message may lie (FUG-710). They are no link
//! and no file reference, so they are not part of the annotations.

use std::collections::HashSet;

use super::{annotate_text, scan, Collected, MAX_ANNOTATED_TEXT};
use crate::fileref::find_mentions;
use crate::text::prefix;

/// The longest folder read.
const MAX_FOLDER: usize = 512;

/// A code span or link target that ends in a slash, without it; `None` for anything else.
pub(super) fn folder_of(written: &str) -> Option<&str> {
    let folder = written.trim().strip_suffix('/')?.trim_end_matches('/');
    let odd = folder.is_empty() || folder.len() > MAX_FOLDER || folder.contains("://") || folder.contains(['\n', '\0', '*']);
    (!odd).then_some(folder)
}

/// The folders of `text`, at most `limit`: first those written as folders, then the folder of each file it lists.
pub fn folders_named(text: &str, user: bool, limit: usize) -> Vec<String> {
    let read = prefix(text, MAX_ANNOTATED_TEXT);
    let mut found = Vec::new();
    if user {
        found.extend(find_mentions(read, super::MAX_FILE_REFS).0.into_iter().filter(|m| m.file.folder).map(|m| m.file.path));
    } else {
        let mut collected = Collected::default();
        let budget = super::budget(read.len());
        scan::scan_text(&mut collected, read, budget);
        found = collected.folders;
    }
    let listed = annotate_text(read, user).map(|notes| notes.file_refs).unwrap_or_default();
    let files = listed.iter().filter(|note| !note.file.folder);
    found.extend(files.filter_map(|note| note.file.path.rsplit_once('/')).map(|(folder, _)| folder.to_owned()));
    let mut seen = HashSet::new();
    found.retain(|folder| !folder.is_empty() && seen.insert(folder.clone()));
    found.truncate(limit);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_a_message_are_those_written_as_folders_then_those_of_its_files() {
        let text = "The file is in `some-service/docs/plans/`: the plan is `2026-12-31-example.md`, \
                    beside [the notes](notes/) and `other/deep/x.rs`, not `https://example.com/a/`.";
        assert_eq!(folders_named(text, false, 16), ["some-service/docs/plans", "notes", "other/deep"]);
        assert_eq!(folders_named(text, false, 1), ["some-service/docs/plans"]);
        assert_eq!(folders_named("see @docs/plans/ for `x.md`", true, 16), ["docs/plans"]);
        assert!(folders_named("`/` `a*/` no folder", false, 16).is_empty());
    }
}
