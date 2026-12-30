//! The comparison behind the changed-line marks.

use std::time::Duration;

use super::super::line_diff::{differences, Differences, ANSWER_BYTES, CHANGE_BYTES, MAX_CHANGES};

const AMPLE: Duration = Duration::from_secs(60);

fn found(baseline: &str, current: &str, full: i64) -> Differences {
    differences(baseline, current, full, AMPLE).unwrap()
}

/// Each change as (kind, start_line, line_count, old_start_line, old_line_count, old_text).
fn shown(of: &Differences) -> Vec<(&str, i64, i64, i64, i64, &str)> {
    of.changes
        .iter()
        .map(|c| (c.kind.as_str(), c.start_line, c.line_count, c.old_start_line, c.old_line_count, c.old_text.as_str()))
        .collect()
}

#[test]
fn added_changed_and_deleted_lines_are_told_apart() {
    let added = found("a\nb", "a\nx\ny\nb", 0);
    assert_eq!((shown(&added), added.added, added.removed), (vec![("added", 2, 2, 2, 0, "")], 2, 0));
    let changed = found("a\nb\nc", "a\nB\nc", 0);
    assert_eq!((shown(&changed), changed.added, changed.removed), (vec![("changed", 2, 1, 2, 1, "b")], 1, 1));
    let deleted = found("a\nb\nc", "a\nc", 0);
    assert_eq!((shown(&deleted), deleted.added, deleted.removed), (vec![("deleted", 2, 0, 2, 1, "b")], 0, 1));
    // At the end the line is one past the last.
    assert_eq!(shown(&found("a\nb\nc", "a", 0)), [("deleted", 2, 0, 2, 2, "b\nc")]);
    // A file the turn created, and one it emptied.
    assert_eq!(shown(&found("", "a\nb", 0)), [("added", 1, 2, 1, 0, "")]);
    assert_eq!(shown(&found("a", "", 0)), [("deleted", 1, 0, 1, 1, "a")]);
}

#[test]
fn line_endings_and_the_byte_order_mark_are_no_change() {
    assert!(found("a\nb", "a\r\nb\r", 0).changes.is_empty());
    assert!(found("a\nb", "\u{feff}a\nb", 0).changes.is_empty());
    // A baseline of mixed endings is the file as it was, its final newline included.
    assert!(found("a\r\nb\nc\n", "a\r\nb\nc", 0).changes.is_empty());
    // Whitespace and a blank line at the end are changes.
    assert_eq!(shown(&found("a", "a ", 0)), [("changed", 1, 1, 1, 1, "a")]);
    assert_eq!(shown(&found("a", "a\n", 0)), [("added", 2, 1, 2, 0, "")]);
}

#[test]
fn old_text_is_cut_and_given_whole_only_when_asked_for() {
    // Three bytes a character, so that the cap falls inside one.
    let long = "€".repeat(CHANGE_BYTES);
    let cut = found(&long, "x", 0);
    assert!(cut.changes[0].old_text_cut && cut.changes[0].old_text.len() == CHANGE_BYTES - CHANGE_BYTES % 3);
    let whole = found(&long, "x", 1);
    assert_eq!((whole.changes[0].old_text_cut, whole.changes[0].old_text.len()), (false, long.len()));
}

#[test]
fn a_comparison_out_of_time_has_no_answer() {
    assert!(differences("a", "b", 0, Duration::ZERO).is_none());
}

#[test]
fn each_place_that_differs_is_a_change_of_its_own() {
    let two = found("a\nb\nc\nd\ne", "A\nb\nc\ne\nf", 0);
    assert_eq!(shown(&two), [("changed", 1, 1, 1, 1, "a"), ("deleted", 4, 0, 4, 1, "d"), ("added", 5, 1, 6, 0, "")]);
    assert_eq!((two.added, two.removed), (2, 2));
}

#[test]
fn an_answer_is_bounded_in_old_text_and_in_places() {
    // Every other line changed: each is a place of its own.
    let file = |lines: usize, word: &str| (0..lines).map(|n| format!("{n}\n{word}")).collect::<Vec<_>>().join("\n");
    let long = "y".repeat(CHANGE_BYTES);
    let many = found(&file(ANSWER_BYTES / CHANGE_BYTES + 2, &long), &file(ANSWER_BYTES / CHANGE_BYTES + 2, "x"), 0);
    assert_eq!(many.changes.iter().map(|change| change.old_text.len()).sum::<usize>(), ANSWER_BYTES);
    assert!(many.changes.last().unwrap().old_text_cut);
    assert_eq!(differences(&file(MAX_CHANGES, "a"), &file(MAX_CHANGES, "b"), 0, AMPLE).unwrap().changes.len(), MAX_CHANGES);
    assert!(differences(&file(MAX_CHANGES + 1, "a"), &file(MAX_CHANGES + 1, "b"), 0, AMPLE).is_none());
}

#[test]
fn a_change_stands_on_the_line_where_it_is() {
    // The comparison library gave both of these the second line.
    let found = found("b\na", "a\na", 0);
    assert_eq!(shown(&found), [("deleted", 1, 0, 1, 1, "b"), ("added", 2, 1, 3, 0, "")]);
}

/// The next of a fixed run of numbers below `bound` (xorshift), the same every time.
fn next(state: &mut u64, bound: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state % bound as u64) as usize
}

#[test]
fn the_changes_of_many_small_edits_make_the_new_text_from_the_old() {
    // Lines that repeat, as blank lines and braces do in real files.
    const LINES: [&str; 6] = ["a", "b", "c", "", "{", "}"];
    let mut state = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..4_000 {
        let old: Vec<&str> = (0..next(&mut state, 14)).map(|_| LINES[next(&mut state, LINES.len())]).collect();
        let mut new = old.clone();
        for _ in 0..=next(&mut state, 4) {
            let at = next(&mut state, new.len() + 1);
            let line = LINES[next(&mut state, LINES.len())];
            match next(&mut state, 3) {
                0 => new.insert(at, line),
                1 if at < new.len() => drop(new.remove(at)),
                _ if at < new.len() => new[at] = line,
                _ => new.push(line),
            }
        }
        // One empty line and no line are the same text, and a last empty one is its newline.
        if old.last() == Some(&"") || new.last() == Some(&"") {
            continue;
        }
        let (before, after) = (old.join("\n"), new.join("\n"));
        let found = found(&before, &after, 0);
        let (mut made, mut from) = (Vec::new(), 0);
        for (at, change) in found.changes.iter().enumerate() {
            let (start, len) = (change.start_line as usize - 1, change.line_count as usize);
            let (old_start, old_len) = (change.old_start_line as usize - 1, change.old_line_count as usize);
            // Ascending with an unchanged line between two, on both sides.
            assert!(at == 0 || old_start > from, "{before:?} {after:?}: {:?}", shown(&found));
            made.extend_from_slice(&old[from..old_start]);
            assert_eq!(made.len(), start, "{before:?} {after:?}: {:?}", shown(&found));
            assert_eq!(change.old_text, old[old_start..old_start + old_len].join("\n"));
            made.extend_from_slice(&new[start..start + len]);
            from = old_start + old_len;
        }
        made.extend_from_slice(&old[from..]);
        assert_eq!(made, new, "{before:?}: {:?}", shown(&found));
    }
}
