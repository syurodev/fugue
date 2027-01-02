//! Which letters are named.

use super::foreign_letter;

#[test]
fn accents_are_not_another_script() {
    assert_eq!(foreign_letter("kh\u{e1}ch_h\u{e0}ng", &["khach_hang"]), None);
    // The same written with combining marks.
    assert_eq!(foreign_letter("kha\u{301}ch", &["khach"]), None);
}

#[test]
fn a_letter_of_another_script_is_named_also_beside_accents() {
    let named = Some("the Cyrillic letter \"\u{440}\" (U+0440)".to_owned());
    assert_eq!(foreign_letter("db.\u{440}roxy.test", &[]), named);
    assert_eq!(foreign_letter("db.\u{440}roxy.test", &["db.pr\u{f3}xy.test"]), named);
}

#[test]
fn a_whole_word_of_another_script_is_named_where_the_saved_one_is_latin() {
    let cyrillic = "\u{441}\u{43e}\u{440}";
    assert!(foreign_letter(cyrillic, &["cop"]).is_some_and(|named| named.contains("Cyrillic")));
    assert_eq!(foreign_letter(cyrillic, &["\u{441}\u{44b}\u{440}"]), None, "one script");
    assert_eq!(foreign_letter(cyrillic, &[]), None);
    assert_eq!(foreign_letter("cop", &[cyrillic]), None, "the Latin side names nothing");
}

#[test]
fn a_mathematical_letter_is_named_and_the_scripts_of_one_language_are_one() {
    assert_eq!(foreign_letter("\u{1d41d}b.test", &[]), Some("the unusual letter \"\u{1d41d}\" (U+1D41D)".to_owned()));
    // Kana, its long vowel mark and Chinese characters.
    assert_eq!(foreign_letter("\u{30b5}\u{30fc}\u{30d0}\u{30fc}\u{306e}\u{6771}", &[]), None);
    assert!(foreign_letter("/home/\u{6771}/ca.pem", &[]).is_some_and(|named| named.contains("Han")));
}
