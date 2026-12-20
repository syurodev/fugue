//! The layout rules: restore once, never write over an unrestored layout, debounce-ready coalescing, and the CAS retry.

use super::*;

fn doc(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn loaded(revision: u64, text: &str) -> Result<Loaded, ()> {
    Ok(Loaded { revision, document: doc(text), higher_schema: false })
}

fn put(expected_revision: u64, text: &str) -> Option<Send> {
    Some(Send::Put { expected_revision, document: doc(text) })
}

/// A sync that read `revision` with `text` stored and took the restore.
fn ready(revision: u64, text: &str) -> LayoutSync {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), Some(Send::Load));
    assert_eq!(sync.loaded(1, loaded(revision, text)), None);
    if sync.restore_ready() {
        assert_eq!(sync.take_restore(), Some(doc(text)));
    }
    sync
}

#[test]
fn the_first_read_decides_a_restore_that_is_taken_once() {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), Some(Send::Load));
    // One read at a time.
    assert_eq!(sync.connected(), None);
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
    // The restore happened: what the grid is now is the baseline, not a change.
    assert_eq!(sync.take_restore(), Some(doc("saved")));
    sync.baseline(Some(doc("saved-normalised")));
    assert_eq!(sync.take_write(), None);
    assert!(!sync.changed(doc("saved-normalised")));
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
fn a_failed_first_read_is_asked_again_when_the_link_comes_back() {
    let mut sync = LayoutSync::new();
    assert_eq!(sync.connected(), Some(Send::Load));
    assert_eq!(sync.loaded(1, Err(())), None);
    assert_eq!(sync.connected(), Some(Send::Load));
}

#[test]
fn a_late_answer_to_an_older_read_is_dropped() {
    let mut sync = LayoutSync::new();
    sync.connected();
    assert_eq!(sync.loaded(5, loaded(1, "new")), None);
    assert_eq!(sync.loaded(4, loaded(0, "")), None);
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
    // The answer frees the line; only the newest waiting document goes out, with the new revision.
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
    // Changed away and back before the debounce ended: nothing differs from what the host holds.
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
    assert_eq!(sync.saved(Err(true)), Some(Send::Load));
    // The local layout wins: it is sent again with the revision the host holds now.
    assert_eq!(sync.loaded(2, loaded(9, "theirs")), put(9, "mine"));
    assert_eq!(sync.saved(Ok(10)), None);
    assert!(!sync.changed(doc("mine")), "stored is what was written");
}

#[test]
fn the_retry_sends_the_newest_layout_when_one_arrived_meanwhile() {
    let mut sync = ready(2, "a");
    sync.changed(doc("one"));
    sync.take_write();
    assert_eq!(sync.saved(Err(true)), Some(Send::Load));
    sync.changed(doc("two"));
    assert_eq!(sync.take_write(), None, "the read is running");
    assert_eq!(sync.loaded(2, loaded(5, "theirs")), put(5, "two"));
}

#[test]
fn a_second_conflict_gives_up_until_the_next_change() {
    let mut sync = ready(2, "a");
    sync.changed(doc("mine"));
    sync.take_write();
    sync.saved(Err(true));
    assert_eq!(sync.loaded(2, loaded(9, "theirs")), put(9, "mine"));
    // No third attempt, no read.
    assert_eq!(sync.saved(Err(true)), None);
    assert_eq!(sync.take_write(), None);
    // The next change starts fresh: one write, and one retry if it conflicts again.
    assert!(sync.changed(doc("next")));
    assert_eq!(sync.take_write(), put(9, "next"));
    assert_eq!(sync.saved(Err(true)), Some(Send::Load));
}

#[test]
fn a_failed_reread_gives_up_and_a_newer_schema_found_there_is_left_alone() {
    let mut sync = ready(2, "a");
    sync.changed(doc("mine"));
    sync.take_write();
    sync.saved(Err(true));
    assert_eq!(sync.loaded(2, Err(())), None);
    assert!(sync.changed(doc("again")));
    assert_eq!(sync.take_write(), put(2, "again"));
    sync.saved(Err(true));
    assert_eq!(sync.loaded(3, Ok(Loaded { revision: 6, document: doc("v2"), higher_schema: true })), None);
    assert!(!sync.changed(doc("more")));
}

#[test]
fn another_failure_drops_the_document_and_sends_what_waits() {
    let mut sync = ready(2, "a");
    sync.changed(doc("one"));
    sync.take_write();
    sync.changed(doc("two"));
    assert_eq!(sync.saved(Err(false)), put(2, "two"));
    assert_eq!(sync.saved(Err(false)), None);
    // The revision was not moved by a failure.
    sync.changed(doc("three"));
    assert_eq!(sync.take_write(), put(2, "three"));
}

#[test]
fn a_change_made_while_the_link_was_down_is_written_when_it_comes_back() {
    let mut sync = ready(2, "a");
    sync.changed(doc("b"));
    assert_eq!(sync.connected(), put(2, "b"));
}
