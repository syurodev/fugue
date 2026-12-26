//! The character classes the card decides by. The general categories and scripts are those of
//! Unicode; a code point a table does not know yet counts as unassigned and is escaped.

use unicode_bidi::{bidi_class, BidiClass};
use unicode_general_category::{get_general_category, GeneralCategory};
use unicode_script::{Script, UnicodeScript};

pub(crate) const VS16: char = '\u{FE0F}';
pub(crate) const ZWJ: char = '\u{200D}';

fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    let c = u32::from(c);
    ranges.iter().any(|&(low, high)| c >= low && c <= high)
}

/// `Variation_Selector` and `Other_Default_Ignorable_Code_Point`: invisible, whatever their
/// category.
const INVISIBLE: [(u32, u32); 19] = [
    // The empty note head and the Khitan filler show nothing.
    (0x1D159, 0x1D159),
    (0x16FE4, 0x16FE4),
    (0x034F, 0x034F),
    (0x115F, 0x1160),
    (0x17B4, 0x17B5),
    (0x180B, 0x180D),
    (0x180F, 0x180F),
    (0x2065, 0x2065),
    (0x3164, 0x3164),
    (0xFE00, 0xFE0F),
    (0xFFA0, 0xFFA0),
    (0xFFF0, 0xFFF8),
    (0xE0000, 0xE0000),
    (0xE0002, 0xE001F),
    (0xE0080, 0xE00FF),
    (0xE0100, 0xE01EF),
    (0xE01F0, 0xE0FFF),
    // Braille pattern blank: a symbol that shows nothing.
    (0x2800, 0x2800),
    (0x200B, 0x200F),
];

fn is_letter(c: char) -> bool {
    use GeneralCategory::{LowercaseLetter, ModifierLetter, OtherLetter, TitlecaseLetter, UppercaseLetter};
    matches!(get_general_category(c), UppercaseLetter | LowercaseLetter | TitlecaseLetter | ModifierLetter | OtherLetter)
}

fn is_number(c: char) -> bool {
    use GeneralCategory::{DecimalNumber, LetterNumber, OtherNumber};
    matches!(get_general_category(c), DecimalNumber | LetterNumber | OtherNumber)
}

/// Letters, marks, numbers, punctuation and symbols: what can be seen.
fn is_graphic(c: char) -> bool {
    use GeneralCategory as G;
    is_letter(c)
        || is_number(c)
        || matches!(
            get_general_category(c),
            G::NonspacingMark
                | G::SpacingMark
                | G::EnclosingMark
                | G::ConnectorPunctuation
                | G::DashPunctuation
                | G::OpenPunctuation
                | G::ClosePunctuation
                | G::InitialPunctuation
                | G::FinalPunctuation
                | G::OtherPunctuation
                | G::MathSymbol
                | G::CurrencySymbol
                | G::ModifierSymbol
                | G::OtherSymbol
        )
}

/// Whether `c` could make text look different from what it is: controls other than newline and
/// tab, format characters, separators, non-ASCII spaces, private use, unassigned, and the
/// letters, marks and symbols that are invisible.
pub(crate) fn needs_escape(c: char) -> bool {
    if c == '\n' || c == '\t' || (' '..'\u{7F}').contains(&c) {
        return false;
    }
    in_ranges(c, &INVISIBLE) || !is_graphic(c)
}

/// A mark that stacks on the character before it.
pub(crate) fn is_mark(c: char) -> bool {
    use GeneralCategory::{EnclosingMark, NonspacingMark, SpacingMark};
    u32::from(c) >= 0x300 && matches!(get_general_category(c), NonspacingMark | SpacingMark | EnclosingMark)
}

/// A letter or digit that reads as an ASCII one and is another: full width or mathematical.
pub(crate) fn is_ascii_double(c: char) -> bool {
    in_ranges(c, &[(0xFF10, 0xFF19), (0xFF21, 0xFF3A), (0xFF41, 0xFF5A), (0x1D400, 0x1D7FF)])
}

/// The Cyrillic and Greek letters that read as Latin ones.
pub(crate) fn looks_latin(c: char) -> bool {
    "\u{430}\u{435}\u{43E}\u{440}\u{441}\u{443}\u{445}\u{455}\u{456}\u{458}\u{4BB}\u{51B}\u{51D}\u{501}\
     \u{410}\u{412}\u{415}\u{41A}\u{41C}\u{41D}\u{41E}\u{420}\u{421}\u{422}\u{423}\u{425}\u{405}\u{406}\u{408}\
     \u{3BF}\u{3BD}\u{3C5}\u{3B9}\u{3BA}\u{3C1}\u{3B1}\u{391}\u{392}\u{395}\u{396}\u{397}\u{399}\u{39A}\u{39C}\
     \u{39D}\u{39F}\u{3A1}\u{3A4}\u{3A5}\u{3A7}"
        .contains(c)
}

/// A strong right-to-left character, which can reorder the text around it.
pub(crate) fn is_rtl(c: char) -> bool {
    u32::from(c) >= 0x590 && matches!(bidi_class(c), BidiClass::R | BidiClass::AL)
}

/// A pictograph, which may carry one variation selector or joiner.
pub(crate) fn is_extended_pictographic(c: char) -> bool {
    if c < '\u{A9}' {
        return false;
    }
    const BMP: [(u32, u32); 3] = [(0x2600, 0x27BF), (0x23E9, 0x23F3), (0x2194, 0x2199)];
    const SPARSE: &str = "\u{A9}\u{AE}\u{203C}\u{2049}\u{2122}\u{2139}\u{21A9}\u{21AA}\u{231A}\u{231B}\u{2328}\u{23CF}\u{23F8}\
        \u{23F9}\u{23FA}\u{24C2}\u{25AA}\u{25AB}\u{25B6}\u{25C0}\u{25FB}\u{25FC}\u{25FD}\u{25FE}\u{2934}\u{2935}\u{2B05}\u{2B06}\
        \u{2B07}\u{2B1B}\u{2B1C}\u{2B50}\u{2B55}\u{3030}\u{303D}\u{3297}\u{3299}";
    in_ranges(c, &[(0x1F000, 0x1FAFF)]) || in_ranges(c, &BMP) || SPARSE.contains(c)
}

/// An overlay, strikethrough or solidus mark, used to disguise command text.
pub(crate) fn is_combining_overlay(c: char) -> bool {
    in_ranges(
        c,
        &[(0x0334, 0x0338), (0x0488, 0x0489), (0x20D2, 0x20D3), (0x20D8, 0x20DB), (0x20E5, 0x20E6), (0x20EA, 0x20EB), (0xFE20, 0xFE2F)],
    )
}

/// Part of an identifier.
pub(crate) fn is_token_char(c: char) -> bool {
    is_letter(c) || is_number(c) || c == '_' || c == '-'
}

/// The script a letter counts as, the Japanese and Chinese ones as one; `None` for what belongs
/// to every script.
pub(crate) fn letter_script(c: char) -> Option<Script> {
    if !is_letter(c) {
        return None;
    }
    match c.script() {
        Script::Common | Script::Inherited => None,
        Script::Han | Script::Hiragana | Script::Katakana => Some(Script::Han),
        script @ (Script::Latin
        | Script::Cyrillic
        | Script::Greek
        | Script::Armenian
        | Script::Cherokee
        | Script::Georgian
        | Script::Hebrew
        | Script::Arabic
        | Script::Hangul
        | Script::Devanagari) => Some(script),
        // Every other script counts as one, as in the Go host.
        _ => Some(Script::Unknown),
    }
}
