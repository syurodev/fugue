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
    for c in ['\u{202E}', '\u{202B}', '\u{2067}', '\u{200F}', '\u{061C}', '\u{200B}', '\u{FEFF}', '\u{2800}', '\u{3164}'] {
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
        // Heart on fire, a pirate flag and the flag of England.
        "\u{2764}\u{FE0F}\u{200D}\u{1F525}",
        "\u{1F3F4}\u{200D}\u{2620}\u{FE0F}",
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F} ok",
        // The spaces of French and Japanese.
        "Oui\u{202F}! 東京\u{3000}都",
    ] {
        assert!(matches!(shown(text, CellTone::Normal), (Cow::Borrowed(got), false) if got == text), "{text:?}");
    }
}

#[test]
fn nothing_hides_behind_a_letter_that_is_not_ascii() {
    // Tags anywhere but after the black flag, and past the few that name a region.
    let hidden = written(&format!("ế{}", "\u{E0041}".repeat(3)));
    assert_eq!(hidden, "ế<U+E0041><U+E0041><U+E0041>");
    let flag = written(&format!("\u{1F3F4}{}", "\u{E0061}".repeat(200)));
    assert!(flag.starts_with(&format!("\u{1F3F4}{}<U+E0061>", "\u{E0061}".repeat(6))), "{flag}");
    assert!(written("\u{1F3F4}\u{E007F}\u{E0061}").ends_with("<U+E0061>"), "nothing after the end of a flag");
    // One joiner or selector does its work; another after it only hides.
    assert_eq!(written("ế\u{200D}\u{200D}\u{200D}"), "ế\u{200D}<U+200D><U+200D>");
    assert_eq!(written("ế\u{200C}\u{200D}"), "ế\u{200C}<U+200D>");
    assert_eq!(written("ế\u{FE0F}\u{FE0F}"), "ế\u{FE0F}<U+FE0F>");
    assert_eq!(written("ế\u{FE00}\u{200D}"), "ế\u{FE00}<U+200D>", "only the emoji selector is followed by a joiner");
    assert_eq!(written("ế\u{200D}\u{FE0F}"), "ế\u{200D}<U+FE0F>");
    // A selector that was itself written out opens nothing.
    assert_eq!(written("a\u{FE0F}\u{200D}"), "a<U+FE0F><U+200D>");
}

#[test]
fn a_space_of_another_width_is_marked_not_coded() {
    assert_eq!(written("1\u{00A0}000\u{2009}m\u{2003}x"), "1\u{2423}000\u{2423}m\u{2423}x");
}

#[test]
fn what_is_written_has_the_same_bound_as_what_is_read() {
    let many = "\u{1}".repeat(SHOWN_MAX);
    let (got, cut) = shown(&many, CellTone::Normal);
    assert!(cut && got.chars().count() <= SHOWN_MAX && got.ends_with('>'), "{} {cut}", got.chars().count());
    let breaks = "\n".repeat(SHOWN_MAX);
    let (got, cut) = shown(&breaks, CellTone::Normal);
    assert_eq!((got.chars().count(), cut), (SHOWN_MAX, false));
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
    assert_eq!(spoken("NULL", CellTone::Null, true, false), "null value");
    assert_eq!(spoken("empty", CellTone::Empty, true, false), "empty value");
    // The text that reads like the word is said as text.
    assert_eq!(spoken("NULL", CellTone::Normal, false, false), "NULL");
    assert_eq!(spoken("<nil>", CellTone::Null, false, false), "<nil>");
    assert_eq!(spoken("bad", CellTone::Error, false, true), "error: bad, cut");
}
