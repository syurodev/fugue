use super::*;

fn wire(kind: &str, start_line: i64, old: &str) -> WireChange {
    WireChange {
        kind: kind.to_owned(),
        start_line,
        line_count: 1,
        old_start_line: start_line,
        old_line_count: 1,
        old_text: old.to_owned(),
        ..Default::default()
    }
}

fn marks(status: &str, changes: Vec<WireChange>) -> LineMarks {
    LineMarks::from_wire(WireMarks { status: status.to_owned(), changes, added_lines: 2, removed_lines: 1, ..Default::default() })
}

#[test]
fn an_answer_is_kept_as_places_in_the_file() {
    let LineMarks::Ready { changes, added, removed, .. } = marks("ready", vec![wire("changed", 2, "secret"), wire("deleted", 5, "gone")])
    else {
        panic!("not ready")
    };
    assert_eq!((added, removed, changes.len()), (2, 1, 2));
    assert_eq!((changes[1].kind, changes[1].start_line, &*changes[1].old_text), (ChangeKind::Deleted, 5, "gone"));
    assert!(!format!("{:?} {:?}", changes[0], marks("ready", vec![wire("changed", 2, "secret")])).contains("secret"));
}

#[test]
fn what_is_no_place_in_a_file_is_no_marks_at_all() {
    let too_long = "x".repeat(MAX_CODE_TEXT_BYTES + 1);
    let many = (1..=MAX_LINE_CHANGES as i64 + 1).map(|at| wire("added", at, "")).collect();
    let odd = [
        vec![wire("moved", 1, "")],
        vec![wire("added", 0, "")],
        vec![wire("added", 3, ""), wire("added", 2, "")],
        vec![wire("changed", 1, &too_long)],
        vec![wire("added", 2, ""), WireChange { old_start_line: 2, ..wire("added", 3, "") }],
        many,
    ];
    for changes in odd {
        assert!(marks("ready", changes) == LineMarks::NoBaseline);
    }
    assert!(marks("new status", Vec::new()) == LineMarks::NoBaseline);
    assert!(marks("locked", Vec::new()) == LineMarks::Locked);
    assert!(marks("too_large", Vec::new()) == LineMarks::TooLarge);
}
