use super::*;

fn change(kind: ChangeKind, start_line: u32, line_count: u32, old_start_line: u32, old: &str, old_line_count: u32) -> LineChange {
    LineChange { kind, start_line, line_count, old_start_line, old_line_count, old_text: old.into(), old_text_cut: false }
}

fn answer(turn: &str, changes: Vec<LineChange>) -> LineMarks {
    LineMarks::Ready { turn_id: turn.to_owned(), changes: changes.into(), added: 3, removed: 3 }
}

/// A file of six lines: 2 and 3 added, 5 changed from "was", and "x" and an empty line deleted after it.
fn example() -> LineMarks {
    answer(
        "t",
        vec![
            change(ChangeKind::Added, 2, 2, 2, "", 0),
            change(ChangeKind::Changed, 5, 1, 3, "was", 1),
            change(ChangeKind::Deleted, 7, 0, 5, "x\n", 2),
        ],
    )
}

fn lines(marks: &LineMarks, before: Option<&FileMarks>) -> ChangedLines {
    let FileMarks::Ready(lines) = FileMarks::read(marks, before) else { panic!("not ready") };
    lines
}

fn all_rows(of: &ChangedLines, lines: u32) -> Vec<String> {
    let word = |row| match row {
        CodeRow::Line(line) => line.to_string(),
        CodeRow::Old { old_start_line, at } => format!("old {old_start_line}+{at}"),
    };
    (0..of.rows(lines)).map(|index| word(of.row(index))).collect()
}

#[test]
fn each_line_has_its_mark_and_each_deleted_place_its_line() {
    let marks = lines(&example(), None);
    let marked: Vec<_> = (1..=7).map(|line| marks.mark(line)).collect();
    let (added, changed) = (Some(LineMark::Added), Some(LineMark::Changed));
    assert_eq!(marked, [None, added, added, None, changed, None, None]);
    let places: Vec<u32> = (1..=8).filter(|line| marks.place(*line).is_some()).collect();
    // Added lines have nothing old to show; lines deleted at the end stand one past the last.
    assert_eq!(places, [5, 7]);
}

#[test]
fn old_lines_are_hidden_until_pressed_and_hidden_again_by_a_second_press() {
    let mut marks = lines(&example(), None);
    assert_eq!(all_rows(&marks, 6), ["1", "2", "3", "4", "5", "6"]);
    assert!(marks.toggle(3) && marks.toggle(5));
    assert_eq!(all_rows(&marks, 6), ["1", "2", "3", "4", "old 3+0", "5", "6", "old 5+0", "old 5+1"]);
    assert_eq!(marks.old_lines(5).collect::<Vec<_>>(), ["x", ""]);
    assert_eq!([marks.row_of(4), marks.row_of(5), marks.row_of(6)], [3, 5, 6]);
    assert!(!marks.toggle(3));
    assert_eq!(all_rows(&marks, 6)[4], "5");
    // Nothing to open where nothing stood, or where there is no change.
    assert!(!marks.toggle(2) && !marks.toggle(99));
}

#[test]
fn next_and_previous_go_round_the_changes() {
    let marks = lines(&example(), None);
    assert_eq!([marks.next(0), marks.next(2), marks.next(5), marks.next(7)], [Some(2), Some(5), Some(7), Some(2)]);
    assert_eq!([marks.previous(7), marks.previous(3), marks.previous(2)], [Some(5), Some(2), Some(7)]);
    let none = lines(&answer("t", Vec::new()), None);
    assert_eq!((none.next(1), none.previous(1)), (None, None));
}

#[test]
fn what_is_open_stays_through_a_read_of_the_same_turn_only() {
    let mut marks = lines(&example(), None);
    assert!(marks.toggle(3) && marks.toggle(5));
    let before = FileMarks::Ready(marks);
    // The user wrote: the change that began at old line 3 is gone.
    let edited = answer("t", vec![change(ChangeKind::Deleted, 6, 0, 5, "x\n", 2)]);
    let same = lines(&edited, Some(&before));
    assert!(same.is_open(5) && !same.is_open(3));
    let next = lines(&example(), Some(&FileMarks::NoBaseline));
    assert!(!next.is_open(5));
    let LineMarks::Ready { changes, .. } = example() else { panic!("not ready") };
    assert!(!lines(&answer("u", changes.to_vec()), Some(&before)).is_open(5));
}

#[test]
fn the_totals_are_written_with_a_minus_sign_and_only_for_a_change() {
    assert_eq!(lines(&example(), None).totals().as_deref(), Some("+3 −3"));
    assert_eq!(lines(&answer("t", Vec::new()), None).totals(), None);
}
