//! What marks do not outlive: another file, another session, a refused read.

use super::*;

#[test]
fn a_late_answer_for_the_session_before_brings_no_marks() {
    let (mut reads, mut state) = reading();
    state.open("w", CodeTab { root: "r".into(), path: "a".into(), session_id: Some("s1".into()), ..CodeTab::default() });
    reads.sync(true, &state);
    let at = reads.want.clone().unwrap();
    // Asked before the tab was opened from s1, answered after.
    reads.apply(&CodeUpdate::Read {
        owner: reads.owner,
        seq: 9,
        at,
        session: String::new(),
        result: Ok(Box::new(read("s2", text("two")))),
        marks: Some(marks("before")),
    });
    assert!(reads.marks().is_none());
}

#[test]
fn no_marks_stay_from_another_file_session_or_refused_read() {
    let marked = |reads: &mut CodeReads, seq: u64| {
        let mut update = reads.answer_marked(read("s1", text("one"))).unwrap();
        if let CodeUpdate::Read { seq: held, .. } = &mut update {
            *held = seq;
        }
        reads.apply(&update);
        assert!(reads.marks().is_some());
    };
    let (mut reads, mut state) = reading();
    marked(&mut reads, 2);
    // Clicked in a session: asked whole, and nothing of the other turn stands meanwhile.
    state.open("w", CodeTab { root: "r".into(), path: "a".into(), session_id: Some("s1".into()), ..CodeTab::default() });
    assert_eq!(words(&reads.sync(true, &state)), ["read a "]);
    assert!(reads.marks().is_none() && reads.shown().is_some());
    marked(&mut reads, 3);
    assert!(answer(&mut reads, 4, Err("fs.not_found")).is_empty());
    assert!(reads.marks().is_none());
    marked(&mut reads, 5);
    open(&mut state, "/r/b");
    reads.sync(true, &state);
    assert!(reads.marks().is_none());
}
