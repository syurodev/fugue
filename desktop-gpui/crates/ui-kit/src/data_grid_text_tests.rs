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
    assert_eq!(written("ب\u{200D}\u{200D}\u{200D}"), "ب\u{200D}<U+200D><U+200D>");
    assert_eq!(written("ب\u{200C}\u{200D}"), "ب\u{200C}<U+200D>");
    assert_eq!(written("ế\u{FE0F}\u{FE0F}"), "ế\u{FE0F}<U+FE0F>");
    assert_eq!(written("ế\u{FE00}\u{200D}"), "ế\u{FE00}<U+200D>", "only the emoji selector is followed by a joiner");
    assert_eq!(written("ب\u{200D}\u{FE0F}"), "ب\u{200D}<U+FE0F>");
    // A selector that was itself written out opens nothing.
    assert_eq!(written("a\u{FE0F}\u{200D}"), "a<U+FE0F><U+200D>");
}

#[test]
fn a_non_joiner_may_end_an_ascii_word_before_another_script() {
    for real in ["PDF\u{200C}\u{0647}\u{0627}", "3\u{200C}\u{062A}\u{0627}"] {
        assert_eq!(written(real), real);
    }
    // Before ASCII, a space, another joiner, an unseen letter or nothing, and after a space, it only hides.
    for (bad, want) in [
        ("ab\u{200C}c", "ab<U+200C>c"),
        ("a\u{200C} b", "a<U+200C> b"),
        ("a\u{200C}", "a<U+200C>"),
        ("a\u{200C}\u{200C}\u{0628}", "a<U+200C><U+200C>\u{0628}"),
        ("a\u{200C}\u{3164}", "a<U+200C><U+3164>"),
        (" \u{200C}\u{0628}", " <U+200C>\u{0628}"),
        ("a\u{200D}\u{0628}", "a<U+200D>\u{0628}"),
        // A letter of a script that no joiner shapes does not take the ending either.
        ("ab\u{200C}é", "ab<U+200C>é"),
    ] {
        assert_eq!(written(bad), want);
    }
}

#[test]
fn a_joiner_stands_only_after_a_letter_of_a_script_that_uses_it() {
    for real in [
        // Persian, a trailing one too, Syriac, N'Ko, Adlam.
        "می\u{200C}خواهم",
        "ه\u{200C}",
        "\u{0710}\u{200D}",
        "\u{07CA}\u{200D}",
        "\u{1E922}\u{200D}",
        // Devanagari, Sinhala, Bengali, Myanmar, Khmer, Mongolian.
        "क\u{94D}\u{200D}ष",
        "ශ\u{DCA}\u{200D}රී",
        "র\u{200D}\u{9CD}য",
        "က\u{200C}",
        "ក\u{200C}",
        "\u{1820}\u{200D}",
        // A person with a skin tone and a job.
        "\u{1F468}\u{1F3FD}\u{200D}\u{2695}\u{FE0F}",
    ] {
        assert_eq!(written(real), real);
    }
    // Latin, Greek, Cyrillic, Han, Kana, Hangul.
    for letter in ['é', 'α', 'я', '漢', 'か', '한'] {
        for joiner in ['\u{200C}', '\u{200D}'] {
            let code = format!("<U+{:04X}>", u32::from(joiner));
            assert_eq!(written(&format!("caf{letter}{joiner}")), format!("caf{letter}{code}"));
        }
    }
    // Nor by way of an emoji selector after such a letter.
    assert_eq!(written("é\u{FE0F}\u{200D}"), "é\u{FE0F}<U+200D>");
}

#[test]
fn a_joiner_after_an_emoji_stands_only_before_another() {
    // A family, a couple with a heart, a head that shakes.
    for real in [
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{1F469}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F468}",
        "\u{1F642}\u{200D}\u{2194}\u{FE0F}",
    ] {
        assert_eq!(written(real), real);
    }
    for (bad, want) in [
        ("\u{1F468}\u{200D}", "\u{1F468}<U+200D>"),
        ("\u{1F468}\u{200D} x", "\u{1F468}<U+200D> x"),
        ("\u{1F468}\u{200D}x", "\u{1F468}<U+200D>x"),
        ("\u{2764}\u{FE0F}\u{200D}", "\u{2764}\u{FE0F}<U+200D>"),
        ("\u{1F3F4}\u{200D}", "\u{1F3F4}<U+200D>"),
        ("\u{1F468}\u{200C}\u{1F469}", "\u{1F468}<U+200C>\u{1F469}"),
        ("1\u{FE0F}\u{200D}", "1\u{FE0F}<U+200D>"),
        ("\u{0628}\u{FE0F}\u{200D}", "\u{0628}\u{FE0F}<U+200D>"),
    ] {
        assert_eq!(written(bad), want);
    }
}

#[test]
fn a_selector_that_picks_a_form_stands_once_after_its_own_script() {
    for real in ["葛\u{E0100}城", "邉\u{E01EF}", "辻\u{FE00}", "\u{1820}\u{180B}\u{1828}\u{180D}", "\u{1880}\u{180F}"] {
        assert_eq!(written(real), real);
    }
    for (bad, want) in [
        ("葛\u{E0100}\u{E0101}", "葛\u{E0100}<U+E0101>"),
        ("a\u{E0100}", "a<U+E0100>"),
        ("ế\u{E0100}", "ế<U+E0100>"),
        ("葛\u{E01F0}", "葛<U+E01F0>"),
        ("\u{1820}\u{180B}\u{180B}", "\u{1820}\u{180B}<U+180B>"),
        ("a\u{180B}", "a<U+180B>"),
        ("葛\u{180C}", "葛<U+180C>"),
        ("\u{1820}\u{180E}", "\u{1820}<U+180E>"),
        ("\u{1820}\u{180B}\u{200D}", "\u{1820}\u{180B}<U+200D>"),
    ] {
        assert_eq!(written(bad), want);
    }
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
