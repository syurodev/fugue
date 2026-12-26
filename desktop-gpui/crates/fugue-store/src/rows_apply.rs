//! The rules of the row projection's contract as pure functions on a list of rows (FUG-409): the tail replace, the
//! turn read, older pages and the difference between two lists. They know nothing of the host or of GPUI.
//!
//! A row "names" the items it draws: its item, its group's items, the entries' items and their children. The
//! sequence of an item comes from the items lists of earlier responses; 0 means no sequence yet (it is still
//! streaming) and so does an item the lists never named.

use fugue_hostlink::pb::transcript::TranscriptRowRecord as Row;

/// What changed in a list of rows: `removed` rows at `at` became `inserted` rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub removed: usize,
    pub inserted: usize,
    /// How many of these, from the start, are the row that was there with other contents (same key).
    pub kept: usize,
}

impl Splice {
    /// The rows that changed in place, and what is left to take out and put in after them.
    pub fn parts(&self) -> (std::ops::Range<usize>, std::ops::Range<usize>, usize) {
        let from = self.at + self.kept;
        (self.at..from, from..self.at + self.removed, self.inserted - self.kept)
    }
}

/// Every item id a row draws, with repeats.
pub fn names(row: &Row) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    if !row.item_id.is_empty() {
        out.push(&row.item_id);
    }
    if let Some(group) = &row.group {
        out.extend(group.item_ids.iter().map(String::as_str));
        for entry in &group.entries {
            out.push(&entry.item_id);
            out.extend(entry.item_ids.iter().chain(&entry.child_item_ids).map(String::as_str));
        }
    }
    out.retain(|id| !id.is_empty());
    out
}

/// The common start and end of two lists leave one changed span; `None` when they are equal.
pub fn diff(old: &[Row], new: &[Row]) -> Option<Splice> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (removed, inserted) = (old.len() - prefix - suffix, new.len() - prefix - suffix);
    let (gone, came) = (&old[prefix..prefix + removed], &new[prefix..prefix + inserted]);
    let kept = gone.iter().zip(came).take_while(|(a, b)| a.key == b.key).count();
    (removed + inserted > 0).then_some(Splice { at: prefix, removed, inserted, kept })
}

/// The tail replace: every held row that names an item at or after `start`, or one with sequence 0, goes, and the
/// response's rows take their place at the end.
pub fn tail_replace(rows: &mut Vec<Row>, new: Vec<Row>, start: u64, seq_of: &dyn Fn(&str) -> u64) -> Option<Splice> {
    let goes = |row: &Row| names(row).into_iter().any(|id| matches!(seq_of(id), 0) || seq_of(id) >= start);
    let lo = rows.iter().position(&goes).unwrap_or(rows.len());
    let old = rows.split_off(lo);
    let mut next: Vec<Row> = old.iter().filter(|row| !goes(row)).cloned().collect();
    next.extend(new);
    let splice = diff(&old, &next).map(|s| Splice { at: lo + s.at, ..s });
    rows.extend(next);
    splice
}

/// The turn read: only a held row that names at least one item with a sequence, and whose item sequences all lie in
/// `[start, end]`, goes. A row that names an item with sequence 0 is never touched. The response's rows take the
/// place of the first row that went, or stand before the first row that is newer.
pub fn turn_replace(rows: &mut Vec<Row>, new: Vec<Row>, start: u64, end: u64, seq_of: &dyn Fn(&str) -> u64) -> Option<Splice> {
    let sequences = |row: &Row| names(row).into_iter().map(seq_of).collect::<Vec<u64>>();
    let goes = |row: &Row| {
        let all = sequences(row);
        !all.is_empty() && all.iter().all(|&s| s > 0 && (start..=end).contains(&s))
    };
    let newer = |row: &Row| {
        let all = sequences(row);
        all.contains(&0) || all.iter().any(|&s| s > end)
    };
    let lo = rows.iter().position(&goes).or_else(|| rows.iter().position(&newer)).unwrap_or(rows.len());
    let old = rows.split_off(lo);
    let mut next = new;
    next.extend(old.iter().filter(|row| !goes(row)).cloned());
    let splice = diff(&old, &next).map(|s| Splice { at: lo + s.at, ..s });
    rows.extend(next);
    splice
}

/// An older page goes in front. A row whose key is already held stays as it is held (the group a cut ran through
/// keeps the key of the item that truly starts it). Returns how many rows were added.
pub fn prepend_older(rows: &mut Vec<Row>, older: Vec<Row>) -> usize {
    let held: std::collections::HashSet<&str> = rows.iter().map(|row| row.key.as_str()).collect();
    let fresh: Vec<Row> = older.into_iter().filter(|row| !held.contains(row.key.as_str())).collect();
    let count = fresh.len();
    rows.splice(0..0, fresh);
    count
}
