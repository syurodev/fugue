//! Which compactions make the context usage stale (FUG-581): one that finishes after the session was first read, once.

use fugue_hostlink::pb::transcript::transcript_row_spec::Detail;
use fugue_hostlink::pb::transcript::TranscriptCompactedRow;

use super::*;

fn compaction(id: &str, sequence: u64, revision: u64, phase: &str) -> TranscriptRowItem {
    let detail = Detail::Compacted(TranscriptCompactedRow { phase: phase.into(), ..Default::default() });
    let spec = TranscriptRowSpec { detail: Some(detail), ..Default::default() };
    TranscriptRowItem { spec: Some(spec), ..item(id, sequence, revision) }
}

fn answer(s: &mut RowsState, reads: &[Read], items: Vec<TranscriptRowItem>, start: u64, sequence: u64) -> Step {
    let rows = items.iter().map(|i| msg(&i.item_id, "notice")).collect();
    let end = items.iter().map(|i| i.sequence).max().unwrap_or(0);
    s.on_window("s", tag(reads), Ok(window(rows, items, start, end, sequence)))
}

/// A session whose first window starts at `start` and holds `items`; `true` when that window reported a compaction.
fn first(items: Vec<TranscriptRowItem>, start: u64) -> (RowsState, bool) {
    let mut s = RowsState::default();
    let reads = s.select(Some("s".into())).reads;
    let step = answer(&mut s, &reads, items, start, 10);
    (s, step.change.compacted)
}

/// A state event, then the tail answered with `items`.
fn tail(s: &mut RowsState, items: Vec<TranscriptRowItem>, sequence: u64) -> bool {
    let reads = s.on_live("s", Live::State).reads;
    let start = s.window_start;
    answer(s, &reads, items, start, sequence).change.compacted
}

#[test]
fn a_compaction_that_finishes_is_reported_once() {
    let (mut s, reported) = first(vec![item("u1", 1, 1)], 1);
    assert!(!reported);
    assert!(!tail(&mut s, vec![compaction("c", 4, 1, "running")], 11), "running frees nothing");
    assert!(tail(&mut s, vec![compaction("c", 4, 2, "done")], 12));
    assert!(!tail(&mut s, vec![compaction("c", 4, 2, "done")], 13), "read again");
    assert!(!tail(&mut s, vec![compaction("c", 4, 3, "done")], 14), "the summary was added");
    assert!(tail(&mut s, vec![compaction("d", 9, 1, "done")], 15), "the next one");
}

#[test]
fn a_failed_compaction_is_not_reported() {
    let (mut s, _) = first(vec![item("u1", 1, 1)], 1);
    assert!(!tail(&mut s, vec![compaction("c", 4, 2, "failed")], 11));
}

#[test]
fn a_compaction_running_at_the_first_read_is_reported_when_it_finishes() {
    let (mut s, reported) = first(vec![compaction("c", 7, 1, "running")], 7);
    assert!(!reported);
    assert!(tail(&mut s, vec![compaction("c", 7, 2, "done")], 11));
}

#[test]
fn history_older_pages_and_a_reconnect_are_not_news() {
    let (mut s, reported) = first(vec![compaction("c", 40, 1, "done")], 30);
    assert!(!reported, "history");
    s.has_more = true;
    let reads = s.request_older();
    assert!(!answer(&mut s, &reads, vec![compaction("old", 12, 1, "done")], 12, 11).change.compacted, "older page");
    let reads = s.on_live("s", Live::Resync).reads;
    assert!(!answer(&mut s, &reads, vec![compaction("c", 40, 1, "done")], 30, 12).change.compacted, "after a reconnect");

    // Without one in the first window, one in an older page is still history.
    let (mut s, _) = first(vec![item("u9", 30, 1)], 30);
    s.has_more = true;
    let reads = s.request_older();
    assert!(!answer(&mut s, &reads, vec![compaction("old", 12, 1, "done")], 12, 11).change.compacted);
}
