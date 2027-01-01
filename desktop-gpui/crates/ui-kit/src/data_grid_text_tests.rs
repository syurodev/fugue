use super::*;

fn written(text: &str) -> String {
    shown(text, CellTone::Normal).0.into_owned()
}

#[test]
fn a_missing_and_an_empty_value_are_written_in_words() {
    assert_eq!(shown("", CellTone::Null).0, "NULL");
    assert_eq!(shown("", CellTone::Empty).0, "empty");
    assert_eq!(shown("", CellTone::Normal).0, "");
    assert_eq!(shown("NULL", CellTone::Normal).0, "NULL");
}

#[test]
fn line_breaks_tabs_and_control_characters_are_seen() {
    assert_eq!(written("a\nb\r\nc\rd\u{2028}e"), "a\u{21B5}b\u{21B5}c\u{21B5}d\u{21B5}e");
    assert_eq!(written("a\tb"), "a\u{2192}b");
    assert_eq!(written("a\0b\u{1b}[31m"), "a<U+0000>b<U+001B>[31m");
    assert!(!written("x\u{7f}\n\u{85}").chars().any(char::is_control));
}

#[test]
fn nothing_can_turn_the_row_round_or_hide_in_it() {
    for c in ['\u{202E}', '\u{202B}', '\u{2067}', '\u{200F}', '\u{061C}', '\u{200B}', '\u{FEFF}', '\u{00A0}', '\u{3164}'] {
        let got = written(&format!("ab{c}cd"));
        assert_eq!(got, format!("ab<U+{:04X}>cd", u32::from(c)), "{c:?}");
    }
    // Joiners between plain letters only hide.
    assert_eq!(written("ad\u{200D}min"), "ad<U+200D>min");
}

#[test]
fn emoji_vietnamese_and_right_to_left_text_are_left_as_they_are() {
    for text in [
        "Tiếng Việt có dấu",
        "Tie\u{302}\u{301}ng",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{2764}\u{FE0F} 1\u{FE0F}\u{20E3}",
        "مرحبا بالعالم",
        "שלום",
        "می\u{200C}خواهم",
    ] {
        assert!(matches!(shown(text, CellTone::Normal), (Cow::Borrowed(got), false) if got == text), "{text:?}");
    }
}

#[test]
fn a_long_value_is_cut_by_characters() {
    let long = "ế".repeat(SHOWN_MAX + 1);
    let (got, cut) = shown(&long, CellTone::Normal);
    assert_eq!((got.chars().count(), cut), (SHOWN_MAX, true));
    let (got, cut) = shown(&long[..long.len() - "ế".len()], CellTone::Normal);
    assert_eq!((got.chars().count(), cut), (SHOWN_MAX, false));
}

#[test]
fn a_screen_reader_hears_the_tone() {
    assert_eq!(spoken("NULL", CellTone::Null, false), "NULL");
    assert_eq!(spoken("empty", CellTone::Empty, false), "empty text");
    assert_eq!(spoken("bad", CellTone::Error, true), "error: bad, cut");
}
