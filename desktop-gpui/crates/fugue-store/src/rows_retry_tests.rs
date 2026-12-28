//! The repeats of a first read, without a clock: the store waits, the state counts (FUG-688).

use fugue_hostlink::{Live, RowsWindow, RpcFailure};

use super::*;

fn failure(code: &str) -> RpcFailure {
    RpcFailure { code: code.into() }
}

fn tags(reads: &[Read]) -> Vec<u64> {
    reads.iter().filter_map(|r| if let Read::Rows { tag, .. } = r { Some(*tag) } else { None }).collect()
}

fn selected() -> (RowsState, u64) {
    let mut s = RowsState::default();
    let tag = tags(&s.select(Some("s".into())).reads)[0];
    (s, tag)
}

/// Fails the read `tag` of session `s` and returns the pause that follows.
fn fail(s: &mut RowsState, tag: u64, code: &str) -> Option<Pause> {
    let step = s.on_window("s", tag, Err(failure(code)));
    assert!(tags(&step.reads).is_empty(), "no read goes out straight after a failed one");
    step.pause
}

#[test]
fn a_first_read_is_made_again_three_times_with_growing_pauses_and_then_fails() {
    for code in ["deadline_exceeded", "unavailable"] {
        let (mut s, mut tag) = selected();
        let mut pauses = Vec::new();
        while let Some(pause) = fail(&mut s, tag, code) {
            assert_eq!(s.phase(), Phase::Loading);
            pauses.push(pause.after.as_millis());
            tag = tags(&s.retry_due(pause.tag))[0];
            assert!(s.retry_due(pause.tag).is_empty(), "a pause ends once");
        }
        assert_eq!((pauses, s.phase()), (vec![500, 1000, 2000], Phase::Failed), "{code}");
        // The button starts over.
        let again = tags(&s.retry())[0];
        assert_eq!(fail(&mut s, again, code).map(|p| p.after.as_millis()), Some(500));
    }
}

#[test]
fn another_error_is_not_repeated() {
    for code in ["", "internal", "transcript.session_not_found", "vendor.vault_locked", "resource_exhausted"] {
        let (mut s, tag) = selected();
        assert_eq!((fail(&mut s, tag, code), s.phase()), (None, Phase::Failed), "{code}");
    }
}

#[test]
fn an_event_during_a_pause_reads_nothing_before_its_time() {
    let (mut s, tag) = selected();
    let pause = fail(&mut s, tag, "unavailable").unwrap();
    assert!(tags(&s.on_live("s", Live::State).reads).is_empty());
    assert!(tags(&s.viewport(0, 3)).is_empty());
    assert_eq!(tags(&s.retry_due(pause.tag)).len(), 1);
}

#[test]
fn another_session_ends_the_repeats_of_the_one_before() {
    let (mut s, tag) = selected();
    let pause = fail(&mut s, tag, "unavailable").unwrap();
    assert_eq!(tags(&s.select(Some("t".into())).reads).len(), 1);
    assert!(s.retry_due(pause.tag).is_empty());
}

#[test]
fn a_lock_stops_the_repeats_and_the_unlock_reads_once() {
    let (mut s, tag) = selected();
    let pause = fail(&mut s, tag, "unavailable").unwrap();
    assert!(s.vault(true).reads.is_empty());
    assert!(s.retry_due(pause.tag).is_empty(), "the pause from before the lock is void");
    assert!(tags(&s.on_live("s", Live::State).reads).is_empty());
    assert_eq!(tags(&s.vault(false).reads).len(), 1);
    assert!(tags(&s.vault(false).reads).is_empty());
}

#[test]
fn a_read_that_fails_under_a_lock_waits_for_the_unlock() {
    let (mut s, tag) = selected();
    s.vault(true);
    assert_eq!((fail(&mut s, tag, "unavailable"), s.phase()), (None, Phase::Loading));
    assert_eq!(tags(&s.vault(false).reads).len(), 1);
}

#[test]
fn a_failed_read_of_rows_already_shown_is_not_repeated() {
    let (mut s, tag) = selected();
    let window = RowsWindow {
        rows: Vec::new(),
        items: Vec::new(),
        has_more: false,
        next_before_sequence: 0,
        sequence: 1,
        start_sequence: 0,
        end_sequence: 0,
        partial_turn: false,
    };
    s.on_window("s", tag, Ok(Box::new(window)));
    let tag = tags(&s.on_live("s", Live::State).reads)[0];
    assert_eq!((fail(&mut s, tag, "unavailable"), s.phase()), (None, Phase::Ready));
}

#[test]
fn an_unlock_that_makes_the_stopped_read_gives_the_rows_their_actions_back() {
    let (mut s, tag) = selected();
    fail(&mut s, tag, "unavailable");
    s.on_live("s", Live::Deltas { items: Vec::new(), content_locked: true });
    assert!(s.locked());
    s.vault(true);
    assert_eq!(tags(&s.vault(false).reads).len(), 1);
    assert!(!s.locked());
}

#[test]
fn a_reconnect_ends_the_pause_and_starts_the_tries_over() {
    let (mut s, tag) = selected();
    let pause = fail(&mut s, tag, "unavailable").unwrap();
    let again = tags(&s.reconnected());
    assert_eq!(again.len(), 1);
    assert!(s.retry_due(pause.tag).is_empty(), "the pause from before is void");
    assert!(s.reconnected().is_empty(), "one read at a time");
    assert_eq!(fail(&mut s, again[0], "unavailable").map(|p| p.after.as_millis()), Some(500));
}

#[test]
fn a_reconnect_reads_a_failed_transcript_again() {
    let (mut s, tag) = selected();
    fail(&mut s, tag, "internal");
    assert_eq!(s.phase(), Phase::Failed);
    assert_eq!((tags(&s.reconnected()).len(), s.phase()), (1, Phase::Loading));
}

#[test]
fn a_reconnect_under_a_lock_leaves_the_stopped_read_to_the_unlock() {
    let (mut s, tag) = selected();
    fail(&mut s, tag, "unavailable");
    s.vault(true);
    assert!(s.reconnected().is_empty());
    assert_eq!(tags(&s.vault(false).reads).len(), 1);
}
