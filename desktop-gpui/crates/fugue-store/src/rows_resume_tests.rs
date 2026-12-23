//! The rows of SendMessage calls that resumed a subagent (FUG-592): when their turns are read again.

use super::*;

/// `ready()` with w1 (sequence 3) as a SendMessage row that resumed `run`, an item the list does not hold.
fn ready_with_resumed_row() -> RowsState {
    let mut s = ready();
    s.items.get_mut("w1").unwrap().spec = Arc::new(TranscriptRowSpec { resumed_run_id: "run".into(), ..Default::default() });
    s
}

fn subagent_entry(id: &str) -> Live {
    Live::Item(Box::new(Entry {
        item_id: id.into(),
        kind: TranscriptKind::Subagent,
        sequence: 1,
        revision: 4,
        metadata: Default::default(),
        view: Default::default(),
        content_locked: false,
    }))
}

// The first page holds several turns (window_start 1) and a tail read starts at the newest, so the row's own turn is
// read whether or not it lies below the window start.
#[test]
fn a_change_of_a_resumed_run_reads_the_turn_of_the_row_that_names_it() {
    for window_start in [1, 5] {
        let mut s = ready_with_resumed_row();
        s.window_start = window_start;
        let step = s.on_live("s", subagent_entry("other"));
        assert_eq!(rows_reads(&step.reads), vec![RowsRequest::from(6)]);
        assert!(s.want_turns.is_empty());
        let _ = s.on_live("s", subagent_entry("run"));
        assert_eq!(s.want_turns.iter().copied().collect::<Vec<_>>(), vec![3]);
    }
}

#[test]
fn a_resync_or_a_snapshot_reads_the_turns_of_the_resumed_rows_again() {
    // A resync reads the tail first; the turn waits its place.
    let mut s = ready_with_resumed_row();
    let _ = s.on_live("s", Live::Resync);
    assert_eq!(s.want_turns.iter().copied().collect::<Vec<_>>(), vec![3]);
    // A snapshot that names nothing newer needs no tail read, so the turn is read at once.
    let mut s = ready_with_resumed_row();
    let step = s.on_live("s", Live::Snapshot { entries: Vec::new(), content_locked: false });
    assert_eq!(rows_reads(&step.reads), vec![RowsRequest::turn_of(3)]);
}
