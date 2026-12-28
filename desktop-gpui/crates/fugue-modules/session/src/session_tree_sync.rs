//! How the virtualized list follows the store's rows without losing its scroll (`session_tree_view.rs`).

use std::ops::Range;

use fugue_store::Row;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ListSync {
    Unchanged,
    Splice { old_range: Range<usize>, new_len: usize },
    Reset { len: usize },
}

pub(super) fn row_keys_match(cached: &[String], rows: &[Row]) -> bool {
    cached.len() == rows.len() && cached.iter().zip(rows.iter()).all(|(k, r)| k == &r.key)
}

pub(super) fn diff_row_keys(old: &[String], new: &[String]) -> ListSync {
    if old == new {
        return ListSync::Unchanged;
    }
    let prefix = old.iter().zip(new.iter()).take_while(|(a, b)| a == b).count();
    let old_rem = old.len() - prefix;
    let new_rem = new.len() - prefix;
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take(old_rem.min(new_rem)).take_while(|(a, b)| a == b).count();
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    if prefix == 0 && old_end == old.len() && new_end == new.len() {
        ListSync::Reset { len: new.len() }
    } else {
        ListSync::Splice { old_range: prefix..old_end, new_len: new_end - prefix }
    }
}

#[cfg(test)]
mod tests {
    use super::{diff_row_keys, ListSync};

    fn keys(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn diff_row_keys_detects_unchanged_splice_and_reset() {
        assert_eq!(diff_row_keys(&keys(&[]), &keys(&[])), ListSync::Unchanged);
        assert_eq!(diff_row_keys(&keys(&["a", "b", "c"]), &keys(&["a", "b", "c"])), ListSync::Unchanged);

        // Insert in the middle (e.g. unfolding a group).
        assert_eq!(diff_row_keys(&keys(&["a", "d"]), &keys(&["a", "b", "c", "d"])), ListSync::Splice { old_range: 1..1, new_len: 2 });
        // Remove in the middle (e.g. folding a group).
        assert_eq!(diff_row_keys(&keys(&["a", "b", "c", "d"]), &keys(&["a", "d"])), ListSync::Splice { old_range: 1..3, new_len: 0 });
        // Replace one item at the tail (e.g. show more expanded).
        assert_eq!(diff_row_keys(&keys(&["a", "more"]), &keys(&["a", "b", "c"])), ListSync::Splice { old_range: 1..2, new_len: 2 });
        // Initial load / complete replacement / clear.
        assert_eq!(diff_row_keys(&keys(&[]), &keys(&["a", "b"])), ListSync::Reset { len: 2 });
        assert_eq!(diff_row_keys(&keys(&["a", "b"]), &keys(&["x", "y"])), ListSync::Reset { len: 2 });
        assert_eq!(diff_row_keys(&keys(&["a", "b"]), &keys(&[])), ListSync::Reset { len: 0 });
    }
}
