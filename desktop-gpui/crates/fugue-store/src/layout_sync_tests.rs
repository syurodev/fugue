//! The layout rules: restore once, never write over an unrestored layout, coalescing, the CAS retry, what a failure keeps
//! and what a replaced read may not do.

use super::*;

fn doc(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn loaded(revision: u64, text: &str) -> Result<Loaded, Failure> {
    Ok(Loaded { revision, document: doc(text), higher_schema: false })
}

fn put(expected_revision: u64, text: &str) -> Option<Send> {
    Some(Send::Put { expected_revision, document: doc(text) })
}

fn load(generation: u64) -> Option<Send> {
    Some(Send::Load { generation })
}

/// A sync that read `revision` with `text` stored (generation 1) and took the restore.
fn ready(revision: u64, text: &str) -> LayoutSync {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), load(1));
    assert_eq!(sync.loaded(1, loaded(revision, text)), None);
    if sync.restore_ready() {
        assert_eq!(sync.take_restore(), Some(doc(text)));
    }
    sync
}

#[test]
fn the_first_read_decides_a_restore_that_is_taken_once() {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), load(1));
    assert_eq!(sync.loaded(1, loaded(4, "stored")), None);
    assert!(sync.restore_ready());
    assert_eq!(sync.take_restore(), Some(doc("stored")));
    assert_eq!((sync.restore_ready(), sync.take_restore()), (false, None));
}

#[test]
fn nothing_stored_has_nothing_to_restore() {
    let mut sync = LayoutSync::new();
    sync.connected();
    assert_eq!(sync.loaded(1, loaded(0, "")), None);
    assert!(!sync.restore_ready());
}

#[test]
fn a_change_before_the_read_landed_skips_the_restore_and_is_saved_after_it() {
    let mut sync = LayoutSync::new();
    sync.connected();
    sync.touch();
    assert!(sync.changed(doc("mine")));
    // The debounce ending before the read landed sends nothing: the revision is not known.
    assert_eq!(sync.take_write(), None);
    assert_eq!(sync.loaded(1, loaded(7, "theirs")), put(7, "mine"));
    assert!(!sync.restore_ready());
}

#[test]
fn the_default_layout_of_a_new_launch_is_not_written_over_the_saved_one() {
    let mut sync = LayoutSync::new();
    sync.connected();
    // The frame reports its default grid as soon as it is built, before the answer.
    assert!(sync.changed(doc("default")));
    assert_eq!(sync.loaded(1, loaded(3, "saved")), None);
    assert!(sync.restore_ready());
    assert_eq!(sync.take_write(), None, "the restore has not happened yet");
    assert_eq!(sync.take_restore(), Some(doc("saved")));
    sync.baseline(Some(doc("saved-normalised")));
    assert_eq!(sync.take_write(), None);
    assert!(!sync.changed(doc("saved-normalised")));
}

#[test]
fn a_restore_that_gave_nothing_leaves_what_the_host_holds_as_stored_so_the_grid_is_saved() {
    let mut sync = LayoutSync::new();
    sync.connected();
    sync.loaded(1, loaded(3, "garbage"));
    assert_eq!(sync.take_restore(), Some(doc("garbage")));
    // No baseline: the grid (the default, with an adopted session) differs from the garbage the host holds.
    assert!(sync.changed(doc("default+session")));
    assert_eq!(sync.take_write(), put(3, "default+session"));
}

#[test]
fn a_newer_schema_is_never_restored_or_written() {
    let mut sync = LayoutSync::new();
    sync.connected();
    assert_eq!(sync.loaded(1, Ok(Loaded { revision: 2, document: doc("v2"), higher_schema: true })), None);
    assert!(!sync.restore_ready());
    assert!(!sync.changed(doc("mine")));
    assert_eq!(sync.take_write(), None);
}

#[test]
fn a_failed_first_read_is_asked_once_more_after_a_delay_and_again_when_the_link_comes_back() {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), load(1));
    assert_eq!(sync.loaded(1, Err(Failure::Transient)), Some(Send::LoadLater));
    assert_eq!(sync.retry_read(), load(2));
    assert_eq!(sync.loaded(2, Err(Failure::Transient)), None, "only once");
    assert_eq!(sync.retry_read(), load(3), "an explicit retry is still allowed");
    assert_eq!(sync.loaded(3, Err(Failure::Permanent)), None);
    assert_eq!(sync.connected(), load(4));
}

#[test]
fn a_permanent_read_failure_is_not_retried_and_writes_stay_blocked() {
    let mut sync = LayoutSync::new();
    sync.connected();
    assert_eq!(sync.loaded(1, Err(Failure::Permanent)), None);
    sync.touch();
    assert!(sync.changed(doc("mine")));
    assert_eq!(sync.take_write(), None);
}

#[test]
fn a_first_read_has_answered_once_it_came_back_with_anything() {
    for answer in [Err(Failure::Transient), Err(Failure::Permanent), loaded(1, "a")] {
        let mut sync = LayoutSync::new();
        assert_eq!(sync.connected(), load(1));
        assert!(!sync.read_answered());
        sync.loaded(1, answer);
        assert!(sync.read_answered());
        // A read asked again leaves it so: nothing that waited for the first answer waits again.
        sync.connected();
        assert!(sync.read_answered());
    }
    // A read that could not be sent has failed too.
    let mut sync = LayoutSync::new();
    sync.connected();
    sync.send_failed();
    assert!(sync.read_answered() && !sync.restore_settled());
}

#[test]
fn a_stale_answer_after_the_link_came_back_is_ignored_and_does_not_leave_the_read_stuck() {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), load(1));
    // The link dropped and came back before the answer: the read is asked again, under a new number.
    assert_eq!(sync.connected(), load(2));
    assert_eq!(sync.loaded(1, Err(Failure::Transient)), None);
    assert_eq!(sync.loaded(1, loaded(9, "old")), None);
    assert_eq!(sync.loaded(2, loaded(4, "new")), None);
    assert_eq!(sync.take_restore(), Some(doc("new")));
}

#[test]
fn at_most_one_write_is_in_flight_and_a_newer_change_replaces_the_waiting_one() {
    let mut sync = ready(2, "a");
    assert!(sync.changed(doc("b")));
    assert_eq!(sync.take_write(), put(2, "b"));
    assert!(sync.changed(doc("c")));
    assert!(sync.changed(doc("d")));
    assert_eq!(sync.take_write(), None, "one is in flight");
    assert_eq!(sync.saved(Ok(3)), put(3, "d"));
    assert_eq!(sync.saved(Ok(4)), None);
}

#[test]
fn a_document_equal_to_the_stored_or_the_one_in_flight_is_not_sent() {
    let mut sync = ready(2, "a");
    assert!(!sync.changed(doc("a")));
    assert!(sync.changed(doc("b")));
    sync.take_write();
    assert!(!sync.changed(doc("b")));
    sync.saved(Ok(3));
    assert!(sync.changed(doc("c")));
    assert!(sync.changed(doc("b")));
    assert_eq!(sync.take_write(), None);
}

#[test]
fn a_conflict_reads_again_and_retries_once_with_the_newer_revision() {
    let mut sync = ready(2, "a");
    sync.changed(doc("mine"));
    assert_eq!(sync.take_write(), put(2, "mine"));
    assert_eq!(sync.saved(Err(Failure::Conflict)), load(2));
    assert_eq!(sync.loaded(2, loaded(9, "theirs")), put(9, "mine"));
    assert_eq!(sync.saved(Ok(10)), None);
    assert!(!sync.changed(doc("mine")), "stored is what was written");
}

#[test]
fn the_retry_sends_the_newest_layout_when_one_arrived_meanwhile() {
    let mut sync = ready(2, "a");
    sync.changed(doc("one"));
    sync.take_write();
    assert_eq!(sync.saved(Err(Failure::Conflict)), load(2));
    sync.changed(doc("two"));
    assert_eq!(sync.take_write(), None, "the read is running");
    assert_eq!(sync.loaded(2, loaded(5, "theirs")), put(5, "two"));
}

#[test]
fn a_second_conflict_gives_up_until_the_next_change() {
    let mut sync = ready(2, "a");
    sync.changed(doc("mine"));
    sync.take_write();
    sync.saved(Err(Failure::Conflict));
    assert_eq!(sync.loaded(2, loaded(9, "theirs")), put(9, "mine"));
    assert_eq!(sync.saved(Err(Failure::Conflict)), None);
    assert_eq!(sync.take_write(), None);
    assert!(sync.changed(doc("next")));
    assert_eq!(sync.take_write(), put(9, "next"));
    assert_eq!(sync.saved(Err(Failure::Conflict)), load(3));
}

#[test]
fn a_failed_reread_after_a_conflict_keeps_a_transient_document_and_a_newer_schema_is_left_alone() {
    let mut sync = ready(2, "a");
    sync.changed(doc("mine"));
    sync.take_write();
    sync.saved(Err(Failure::Conflict));
    assert_eq!(sync.loaded(2, Err(Failure::Transient)), None);
    assert_eq!(sync.connected(), put(2, "mine"), "kept for the next connection");
    sync.saved(Err(Failure::Conflict));
    assert_eq!(sync.loaded(3, Ok(Loaded { revision: 6, document: doc("v2"), higher_schema: true })), None);
    assert!(!sync.changed(doc("more")));
}

#[test]
fn a_permanent_failure_drops_the_document_and_sends_what_waits() {
    let mut sync = ready(2, "a");
    sync.changed(doc("one"));
    sync.take_write();
    sync.changed(doc("two"));
    assert_eq!(sync.saved(Err(Failure::Permanent)), put(2, "two"));
    assert_eq!(sync.saved(Err(Failure::Permanent)), None);
    assert_eq!(sync.connected(), None, "nothing was kept");
    sync.changed(doc("three"));
    assert_eq!(sync.take_write(), put(2, "three"));
}

#[test]
fn a_transient_failure_keeps_the_document_and_arms_one_delayed_retry() {
    let mut sync = ready(2, "a");
    sync.changed(doc("one"));
    sync.take_write();
    assert_eq!(sync.saved(Err(Failure::Transient)), Some(Send::PutLater));
    assert_eq!(sync.take_write(), put(2, "one"), "the delay is over");
    assert_eq!(sync.saved(Err(Failure::Transient)), None, "a second failure in a row arms nothing");
    assert_eq!(sync.connected(), put(2, "one"), "a connection sends what was kept");
    sync.changed(doc("two"));
    assert_eq!(sync.saved(Err(Failure::Transient)), Some(Send::PutLater), "a newer change re-arms");
    assert_eq!(sync.take_write(), put(2, "two"), "the newer document replaced the kept one");
    assert_eq!(sync.saved(Ok(3)), None);
}

#[test]
fn a_connection_during_a_write_in_flight_does_not_lose_the_retry_of_its_late_failure() {
    let mut sync = ready(2, "a");
    sync.changed(doc("one"));
    sync.take_write();
    assert_eq!(sync.connected(), None, "the write is in flight");
    assert_eq!(sync.saved(Err(Failure::Transient)), Some(Send::PutLater));
    assert_eq!(sync.take_write(), put(2, "one"));
}

#[test]
fn a_change_made_while_the_link_was_down_is_written_when_it_comes_back() {
    let mut sync = ready(2, "a");
    sync.changed(doc("b"));
    assert_eq!(sync.connected(), put(2, "b"));
}
