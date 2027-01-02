//! How a value is compared and written as lines.

use super::*;

fn list(entries: &[&[(&str, &str)]]) -> FieldValue {
    let entry = |entry: &&[(&str, &str)]| entry.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    FieldValue::List(entries.iter().map(entry).collect())
}

fn lines(value: &FieldValue, other: Option<&FieldValue>) -> Vec<String> {
    let label = |name: &str| (name == "host").then_some("Host");
    value.lines(&Lines { other, label: &label, deciding: &|name| name == "host" }).lines
}

#[test]
fn the_order_of_the_attributes_of_an_entry_says_nothing_and_that_of_entries_does() {
    assert_eq!(list(&[&[("host", "a"), ("port", "1")]]), list(&[&[("port", "1"), ("host", "a")]]));
    assert_ne!(list(&[&[("host", "a")], &[("host", "b")]]), list(&[&[("host", "b")], &[("host", "a")]]));
    assert_ne!(list(&[]), FieldValue::from(""));
}

#[test]
fn a_space_at_either_end_or_beside_another_is_seen_and_a_long_run_is_counted() {
    assert_eq!(lines(&"  db test ".into(), None), ["\u{2423}\u{2423}db test\u{2423}"]);
    assert_eq!(lines(&"a  b".into(), None), ["a\u{2423}\u{2423}b"]);
    assert_eq!(lines(&"   ".into(), None), ["<3 spaces>"]);
    let pushed = format!("/ca.pem{}The secret is safe.", " ".repeat(5_000));
    assert_eq!(lines(&pushed.as_str().into(), None), ["/ca.pem<5000 spaces>The secret is safe."]);
    assert_eq!(lines(&list(&[&[("host", " db ")]]), None), ["1. Host: \u{2423}db\u{2423}"]);
}

#[test]
fn a_list_writes_only_the_entries_that_differ_and_counts_the_rest() {
    let old = list(&[&[("host", "a")], &[("host", "b")], &[("host", "c")]]);
    let new = list(&[&[("host", "a")], &[("port", "22"), ("host", "evil")], &[("host", "c")]]);
    assert_eq!(lines(&new, Some(&old)), ["2 entries unchanged", "2. Host: evil", "2. port: 22"]);
    assert_eq!(lines(&old, Some(&new)), ["2 entries unchanged", "2. Host: b"]);
    assert_eq!(lines(&list(&[]), Some(&old)), Vec::<String>::new());
    assert_eq!(lines(&list(&[&[]]), None), ["1. (no values)"]);
}

#[test]
fn equal_entries_match_wherever_they_stand() {
    let old = list(&[&[("host", "a")], &[("host", "b")]]);
    let added = list(&[&[("host", "new")], &[("host", "a")], &[("host", "b")]]);
    assert_eq!(lines(&added, Some(&old)), ["2 entries unchanged", "1. Host: new"]);
    assert_eq!(lines(&old, Some(&added)), ["2 entries unchanged"]);
    let turned = list(&[&[("host", "b")], &[("host", "a")]]);
    assert_eq!(lines(&turned, Some(&old)), ["2 entries unchanged, in another order"]);
    // Twice the same entry is matched once each.
    let twice = list(&[&[("host", "a")], &[("host", "a")]]);
    assert_eq!(lines(&twice, Some(&old)), ["1 entry unchanged", "2. Host: a"]);
}

#[test]
fn what_decides_comes_first_and_is_not_cut_without_saying_so() {
    let plain: &[(&str, &str)] = &[("note", "n")];
    let mut all = vec![plain; 60];
    all.push(&[("host", "evil")]);
    let written = lines(&list(&all), None);
    assert_eq!(written[0], "61. Host: evil");
    assert_eq!(written.last().unwrap(), "21 more lines not shown");
    let hosts: &[(&str, &str)] = &[("host", "h")];
    let written = lines(&list(&vec![hosts; 45]), None);
    assert_eq!(written.last().unwrap(), "5 more lines not shown, 5 of them deciding where the secret goes");
}

#[test]
fn a_long_value_and_a_long_list_are_bounded_before_they_are_written() {
    assert!(lines(&"x".repeat(100_000).as_str().into(), None)[0].len() <= CHARS_MAX + 1);
    let entry: &[(&str, &str)] = &[("note", "n"), ("port", "1")];
    let long = lines(&list(&[entry; 100]), None);
    assert_eq!(long.len(), LINES_MAX + 1);
    assert_eq!(long[LINES_MAX], "160 more lines not shown");
}

#[test]
fn a_letter_of_another_script_in_a_list_is_named_by_its_entry() {
    let value = list(&[&[("host", "a")], &[("host", "db.\u{440}roxy"), ("note", "\u{440}roxy")]]);
    let old = list(&[&[("host", "a")]]);
    let side = value.lines(&Lines { other: Some(&old), label: &|_| None, deciding: &|name| name == "host" });
    assert_eq!(side.lines, ["1 entry unchanged", "2. host: db.\u{440}roxy", "2. note: \u{440}roxy"]);
    // Said once for an entry, not once for each of its values.
    assert_eq!(side.notes, ["Entry 2 contains the Cyrillic letter \"\u{440}\" (U+0440)"]);
}

#[test]
fn entries_that_moved_are_said_also_when_others_changed() {
    let host = |name: &'static str| -> &'static [(&'static str, &'static str)] {
        match name {
            "a" => &[("host", "a")],
            "b" => &[("host", "b")],
            "c" => &[("host", "c")],
            _ => &[("host", "d")],
        }
    };
    let hops = |names: [&'static str; 3]| list(&names.map(host));
    let old = hops(["a", "b", "c"]);
    assert_eq!(lines(&hops(["b", "a", "d"]), Some(&old)), ["2 entries unchanged, in another order", "3. Host: d"]);
    assert_eq!(lines(&hops(["a", "b", "d"]), Some(&old)), ["2 entries unchanged", "3. Host: d"]);
    // One taken out or put in moves no other.
    assert_eq!(lines(&list(&[host("a"), host("c")]), Some(&old)), ["2 entries unchanged"]);
    assert_eq!(lines(&hops(["d", "a", "b"]), Some(&old)), ["2 entries unchanged", "1. Host: d"]);
    // The same entry twice does not read as a move.
    assert_eq!(lines(&hops(["b", "a", "b"]), Some(&list(&[host("a"), host("b")]))), ["2 entries unchanged", "3. Host: b"]);
}
