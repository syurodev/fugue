//! How a value is compared and written as lines.

use super::*;

fn list(entries: &[&[(&str, &str)]]) -> FieldValue {
    let entry = |entry: &&[(&str, &str)]| entry.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    FieldValue::List(entries.iter().map(entry).collect())
}

fn lines(value: &FieldValue, other: Option<&FieldValue>) -> Vec<String> {
    value.lines(other, |name| (name == "host").then_some("Host"))
}

#[test]
fn the_order_of_the_attributes_of_an_entry_says_nothing_and_that_of_entries_does() {
    assert_eq!(list(&[&[("host", "a"), ("port", "1")]]), list(&[&[("port", "1"), ("host", "a")]]));
    assert_ne!(list(&[&[("host", "a")], &[("host", "b")]]), list(&[&[("host", "b")], &[("host", "a")]]));
    assert_ne!(list(&[]), FieldValue::from(""));
}

#[test]
fn a_space_at_either_end_of_a_value_is_seen() {
    assert_eq!(lines(&"  db test ".into(), None), ["\u{2423}\u{2423}db test\u{2423}"]);
    assert_eq!(lines(&"   ".into(), None), ["\u{2423}\u{2423}\u{2423}"]);
    assert_eq!(lines(&list(&[&[("host", " db ")]]), None), ["1. Host: \u{2423}db\u{2423}"]);
}

#[test]
fn a_list_writes_only_the_entries_that_differ_and_counts_the_rest() {
    let old = list(&[&[("host", "a")], &[("host", "b")], &[("host", "c")]]);
    let new = list(&[&[("host", "a")], &[("host", "evil"), ("port", "22")], &[("host", "c")]]);
    assert_eq!(lines(&new, Some(&old)), ["2 entries unchanged", "2. Host: evil", "2. port: 22"]);
    assert_eq!(lines(&old, Some(&new)), ["2 entries unchanged", "2. Host: b"]);
    assert_eq!(lines(&list(&[]), Some(&old)), Vec::<String>::new());
    assert_eq!(lines(&list(&[&[]]), None), ["1. (no values)"]);
}

#[test]
fn a_long_value_and_a_long_list_are_bounded_before_they_are_written() {
    assert_eq!(lines(&"x".repeat(100_000).as_str().into(), None)[0].len(), CHARS_MAX);
    let entry: &[(&str, &str)] = &[("host", "h"), ("port", "1")];
    let long = lines(&list(&[entry; 100]), None);
    assert_eq!(long.len(), LINES_MAX + 1);
    assert_eq!(long[LINES_MAX], "160 more lines not shown");
}
