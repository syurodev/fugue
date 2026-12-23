use super::*;

fn word(text: &str, caret: usize) -> Option<(MenuKind, usize, String)> {
    word_at(text, caret).map(|w| (w.kind, w.start, w.query))
}

#[test]
fn a_sign_counts_only_at_the_start_or_after_whitespace() {
    assert_eq!(word("/com", 4), Some((MenuKind::Slash, 0, "com".into())));
    assert_eq!(word("hi\n@src", 7), Some((MenuKind::Mention, 3, "src".into())));
    assert_eq!(word("/", 1), Some((MenuKind::Slash, 0, String::new())));
    for (text, caret) in
        [("a/b", 3), ("http://x", 8), ("mail@x", 6), ("/usr/bin", 8), ("@a/../b", 7), ("/com", 0), ("x", 1), ("", 0), ("/a b", 4)]
    {
        assert_eq!(word(text, caret), None, "{text:?} at {caret}");
    }
    // A path's first segment is a command word only while no second slash precedes the caret.
    assert_eq!(word("/usr/bin", 4), Some((MenuKind::Slash, 0, "usr".into())));
}

#[test]
fn offsets_are_utf8_bytes_on_character_boundaries() {
    let text = "tiếng Việt /lệnh tiếp";
    let caret = text.find(" tiếp").unwrap();
    let w = word_at(text, caret).unwrap();
    assert_eq!((w.start, w.end, w.query.as_str()), (text.find('/').unwrap(), caret, "lệnh"));
    // Inside a two-byte character there is no caret.
    assert_eq!(word_at("@é", 2), None);
    // Whitespace of more than one byte starts a word too.
    assert_eq!(word("á\u{3000}@đ", "á\u{3000}@đ".len()), Some((MenuKind::Mention, 5, "đ".into())));
    // The query stops at the caret, the word goes on.
    let w = word_at("/compact rest", 4).unwrap();
    assert_eq!((w.query.as_str(), w.end), ("com", 8));
}

#[test]
fn a_pick_replaces_only_the_word_and_never_doubles_a_space() {
    let text = "xem /co  nữa";
    let w = word_at(text, "xem /co".len()).unwrap();
    let edit = word_edit(text, &w, "/compact");
    let mut out = text.to_owned();
    out.replace_range(edit.range.clone(), &edit.insert);
    assert_eq!(out, "xem /compact  nữa");
    assert_eq!(&out[..edit.caret], "xem /compact ");
    let end = word_at("@sr", 3).unwrap();
    assert_eq!(word_edit("@sr", &end, "@src/lib.rs"), Edit { range: 0..3, insert: "@src/lib.rs ".into(), caret: 12 });
    assert_eq!(folder_edit(&end, "src"), Edit { range: 0..3, insert: "@src/".into(), caret: 5 });
}

#[test]
fn a_mention_splits_into_folder_and_needle() {
    assert_eq!(split_mention(""), ("", ""));
    assert_eq!(split_mention("main"), ("", "main"));
    assert_eq!(split_mention("src/"), ("src", ""));
    assert_eq!(split_mention("/src/a/ti"), ("src/a", "ti"));
}

#[test]
fn a_name_with_a_control_character_or_newline_is_refused() {
    assert!(safe_name("báo cáo.md"));
    for name in ["", "a\nb", "a\tb", "a\u{7}", "a\u{2028}b", "\u{1b}[31m"] {
        assert!(!safe_name(name), "{name:?}");
    }
}
