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

#[test]
fn two_long_old_texts_opened_at_once_are_both_had_whole_and_stay_so() {
    let (mut reads, _) = reading();
    let file = |stamp: &str| read(stamp, text("one"));
    let mut seq = 1;
    let mut take = |reads: &mut CodeReads, gone: &[(u32, &str, bool)]| {
        seq += 1;
        let mut update = reads.answer_changed(file(&seq.to_string()), gone, &[]).unwrap();
        if let CodeUpdate::Read { seq: held, .. } = &mut update {
            *held = seq;
        }
        reads.apply(&update)
    };
    take(&mut reads, &[(1, "a", true), (5, "b", true)]);
    for line in [1, 5] {
        assert!(reads.toggle_old(line));
        reads.show_all(line);
    }
    // The answer for the first was older than this one and was not taken.
    let again = take(&mut reads, &[(1, "a", true), (5, "b and the rest", false)]);
    assert!(again.iter().any(|command| matches!(command, CodeCommand::Read { ask, .. } if ask.full_old_line == 1)));
    let again = take(&mut reads, &[(1, "a and the rest", false), (5, "b", true)]);
    assert!(again.iter().all(|command| !matches!(command, CodeCommand::Read { .. })));
    let Some(FileMarks::Ready(lines)) = reads.marks() else { panic!("no marks") };
    for (line, whole) in [(1, "a and the rest"), (5, "b and the rest")] {
        let had: Vec<_> = lines.old_lines(line).collect();
        assert_eq!(had, [whole]);
        assert!(lines.change(line).is_some_and(|change| !change.old_text_cut));
    }
}

#[test]
fn an_old_text_the_host_never_gives_whole_is_asked_for_once_more_only() {
    let (mut reads, _) = reading();
    let mut asks = 0;
    for seq in 1..8 {
        let mut update = reads.answer_changed(read(&seq.to_string(), text("one")), &[(1, "a", true), (5, "b", true)], &[]).unwrap();
        if let CodeUpdate::Read { seq: held, .. } = &mut update {
            *held = seq;
        }
        let commands = reads.apply(&update);
        asks += commands.iter().filter(|command| matches!(command, CodeCommand::Read { .. })).count();
        if seq == 1 {
            for line in [1, 5] {
                reads.toggle_old(line);
                reads.show_all(line);
            }
        }
    }
    assert_eq!(asks, 2);
}
