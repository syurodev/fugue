//! An unlock of the vault under an open session (FUG-662): the rows read while it was locked are read once more.

use fugue_hostlink::pb::transcript::{TranscriptMessageText, TranscriptRowItem, TranscriptRowSpec};

use super::*;

fn row(id: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: id.into(), r#type: "assistant".into(), item_id: id.into(), ..Default::default() }
}

fn item(id: &str, sequence: u64, locked: bool) -> TranscriptRowItem {
    let text = if locked { String::new() } else { format!("words of {id}") };
    let message = TranscriptMessageText { locked, text, ..Default::default() };
    TranscriptRowItem { item_id: id.into(), revision: 1, sequence, spec: Some(TranscriptRowSpec::default()), message: Some(message) }
}

fn window(ids: &[(&str, u64)], locked: bool) -> Box<RowsWindow> {
    Box::new(RowsWindow {
        rows: ids.iter().map(|(id, _)| row(id)).collect(),
        items: ids.iter().map(|(id, sequence)| item(id, *sequence, locked)).collect(),
        has_more: false,
        next_before_sequence: 0,
        sequence: 9,
        start_sequence: ids.first().map_or(0, |(_, s)| *s),
        end_sequence: ids.last().map_or(0, |(_, s)| *s),
        partial_turn: false,
    })
}

fn asked(reads: &[Read]) -> Vec<(u64, RowsRequest)> {
    reads.iter().filter_map(|r| if let Read::Rows { tag, request } = r { Some((*tag, *request)) } else { None }).collect()
}

const HELD: [(&str, u64); 3] = [("m1", 3), ("m2", 5), ("m3", 8)];

/// A session whose first window was read while the vault was locked.
fn read_locked() -> RowsState {
    let mut s = RowsState::default();
    let (tag, _) = asked(&s.select(Some("s".into())).reads)[0];
    s.on_window("s", tag, Ok(window(&HELD, true)));
    assert!(s.locked());
    s
}

#[test]
fn an_unlock_reads_the_held_rows_again_from_the_oldest_and_their_texts_come_with_them() {
    let mut s = read_locked();
    let reads = s.vault(false).reads;
    let [(tag, request)] = asked(&reads)[..] else { panic!("one rows read: {reads:?}") };
    assert_eq!(request, RowsRequest::from(3));
    assert!(!s.locked());

    let step = s.on_window("s", tag, Ok(window(&HELD, false)));
    assert!(!step.change.reset, "the list stays where the user left it");
    assert_eq!(step.change.touched.len(), 3);
    assert_eq!(s.text("m1").map(|t| &*t.body), Some("words of m1"));
    assert!(!s.locked());
    assert!(asked(&s.vault(false).reads).is_empty(), "answered: nothing is held back any more");
}

#[test]
fn a_lock_and_a_repeated_unlock_ask_for_nothing() {
    let mut s = read_locked();
    assert!(s.vault(true).reads.is_empty());
    assert!(s.locked(), "the host's word stands until the unlock");
    assert_eq!(asked(&s.vault(false).reads).len(), 1);
    assert!(asked(&s.vault(false).reads).is_empty(), "the read is on its way");
    assert!(RowsState::default().vault(false).reads.is_empty());
}

#[test]
fn a_lock_during_the_reread_drops_it_and_the_next_unlock_asks_again() {
    let mut s = read_locked();
    let (first, _) = asked(&s.vault(false).reads)[0];
    assert!(s.vault(true).reads.is_empty());
    s.on_window("s", first, Ok(window(&HELD, false)));
    assert!(s.text("m1").is_none(), "the answer from before the lock is not taken");
    s.on_live("s", Live::Snapshot { entries: Vec::new(), content_locked: true });
    assert_eq!(asked(&s.vault(false).reads).len(), 1);
}

#[test]
fn a_read_on_its_way_since_the_lock_is_dropped_and_asked_again() {
    let mut s = RowsState::default();
    let (stale, _) = asked(&s.select(Some("s".into())).reads)[0];
    s.on_live("s", Live::Snapshot { entries: Vec::new(), content_locked: true });
    let [(tag, request)] = asked(&s.vault(false).reads)[..] else { panic!("one rows read") };
    assert_eq!(request, RowsRequest::newest());

    s.on_window("s", stale, Ok(window(&HELD, true)));
    assert!(s.rows().is_empty() && !s.locked(), "the answer from before the unlock changes nothing");
    s.on_window("s", tag, Ok(window(&HELD, false)));
    assert_eq!((s.phase(), s.rows().len()), (Phase::Ready, 3));
}

#[test]
fn a_reread_the_host_cut_short_drops_the_older_rows_from_the_front_and_keeps_the_rest_in_place() {
    // The row that will be dropped shows the state of a run, so a resync reads its turn again while it is known.
    let mut held = window(&HELD, true);
    held.items[0].spec = Some(TranscriptRowSpec { resumed_run_id: "run".into(), ..Default::default() });
    let mut s = RowsState::default();
    let (tag, _) = asked(&s.select(Some("s".into())).reads)[0];
    s.on_window("s", tag, Ok(held));
    let (tag, _) = asked(&s.vault(false).reads)[0];

    let cut = || {
        let mut cut = window(&HELD[1..], false);
        (cut.has_more, cut.next_before_sequence) = (true, 5);
        cut
    };
    let step = s.on_window("s", tag, Ok(cut()));
    assert!(!step.change.reset, "the view stays on the row it shows");
    assert_eq!(step.change.dropped, 1);
    assert_eq!((s.rows().len(), s.has_more(), s.next_before_sequence()), (2, true, 5));
    assert_eq!(s.text("m2").map(|t| &*t.body), Some("words of m2"));
    assert!(s.item("m1").is_none() && s.text("m1").is_none(), "nothing is kept of a dropped row");

    let (tag, _) = asked(&s.on_live("s", Live::Resync).reads)[0];
    assert!(asked(&s.on_window("s", tag, Ok(cut())).reads).is_empty(), "no turn above the gap is read");
    let [(tag, _)] = asked(&s.viewport(0, 1))[..] else { panic!("one older page") };
    s.on_window("s", tag, Ok(window(&[("m1", 3), ("mx", 4)], false)));
    let keys: Vec<&str> = s.rows().iter().map(|row| row.key.as_str()).collect();
    assert_eq!(keys, ["m1", "mx", "m2", "m3"]);
}

#[test]
fn a_cut_reread_that_starts_at_no_held_row_starts_the_list_again_so_no_locked_row_stays() {
    let mut s = read_locked();
    let (tag, _) = asked(&s.vault(false).reads)[0];
    let step = s.on_window("s", tag, Ok(window(&[("m7", 20)], false)));
    assert!(step.change.reset);
    assert_eq!((s.rows().len(), step.change.dropped), (1, 0));
    assert!(HELD.iter().all(|(id, _)| s.item(id).is_none()), "nothing is kept of the rows that went");
}

#[test]
fn a_reread_that_fails_is_asked_again_at_the_next_event_or_move_of_the_view_and_not_before() {
    let mut s = read_locked();
    let (tag, request) = asked(&s.vault(false).reads)[0];
    let step = s.on_window("s", tag, Err(RpcFailure { code: "unavailable".into() }));
    assert!(asked(&step.reads).is_empty(), "never straight after the answer");
    let [(tag, again)] = asked(&s.viewport(1, 0))[..] else { panic!("one rows read") };
    assert_eq!(again, request);

    // An answer older than what is applied counts as failed too.
    let mut old = window(&HELD, false);
    old.sequence = 1;
    assert!(asked(&s.on_window("s", tag, Ok(old)).reads).is_empty());
    let [(tag, again)] = asked(&s.on_live("s", Live::State).reads)[..] else { panic!("one rows read") };
    assert_eq!(again, request);
    s.on_window("s", tag, Ok(window(&HELD, false)));
    assert_eq!(s.text("m1").map(|t| &*t.body), Some("words of m1"));
}

#[test]
fn a_lock_forgets_a_failed_reread() {
    let mut s = read_locked();
    let (tag, _) = asked(&s.vault(false).reads)[0];
    s.on_window("s", tag, Err(RpcFailure { code: "unavailable".into() }));
    s.vault(true);
    assert!(asked(&s.viewport(1, 0)).is_empty());
}
