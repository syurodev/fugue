//! What Go's tables (Unicode 17) say differently from `unicode-general-category` (Unicode 16):
//! the characters added since, and the one letter that changed. A class here only has to answer
//! the predicates of `text`, so a new mark or symbol is just `OtherSymbol`.

use std::ops::RangeInclusive;

use unicode_general_category::GeneralCategory as Category;

const UPPER: &[RangeInclusive<u32>] = &[0xA7CE..=0xA7CE, 0xA7D2..=0xA7D2, 0xA7D4..=0xA7D4, 0x16EA0..=0x16EB8];

const LOWER: &[RangeInclusive<u32>] = &[0xA7CF..=0xA7CF, 0x16EBB..=0x16ED3];

#[allow(clippy::single_range_in_vec_init)] // one range of a list like the others
const DIGIT: &[RangeInclusive<u32>] = &[0x11DE0..=0x11DE9];

/// Letters without case. U+0295 was a lowercase letter before.
const LETTER: &[RangeInclusive<u32>] = &[
    0x295..=0x295,
    0x88F..=0x88F,
    0xC5C..=0xC5C,
    0xCDC..=0xCDC,
    0xA7F1..=0xA7F1,
    0x10940..=0x10959,
    0x10EC5..=0x10EC7,
    0x11DB0..=0x11DDB,
    0x16FF2..=0x16FF3,
    0x187F8..=0x187FF,
    0x18D09..=0x18D1E,
    0x18D80..=0x18DF2,
    0x1E6C0..=0x1E6DE,
    0x1E6E0..=0x1E6E2,
    0x1E6E4..=0x1E6E5,
    0x1E6E7..=0x1E6ED,
    0x1E6F0..=0x1E6F4,
    0x1E6FE..=0x1E6FF,
    0x2B73A..=0x2B73F,
    0x2CEA2..=0x2CEAD,
    0x323B0..=0x33479,
];

/// The rest of the new printable characters: marks and symbols.
const PRINTED: &[RangeInclusive<u32>] = &[
    0x1ACF..=0x1ADD,
    0x1AE0..=0x1AEB,
    0x20C1..=0x20C1,
    0x2B96..=0x2B96,
    0xFBC3..=0xFBD2,
    0xFD90..=0xFD91,
    0xFDC8..=0xFDCE,
    0x10ED0..=0x10ED8,
    0x10EFA..=0x10EFB,
    0x11B60..=0x11B67,
    0x16FF4..=0x16FF6,
    0x1CCFA..=0x1CCFC,
    0x1CEBA..=0x1CED0,
    0x1CEE0..=0x1CEF0,
    0x1E6E3..=0x1E6E3,
    0x1E6E6..=0x1E6E6,
    0x1E6EE..=0x1E6EF,
    0x1E6F5..=0x1E6F5,
    0x1F6D8..=0x1F6D8,
    0x1F777..=0x1F77A,
    0x1F8D0..=0x1F8D8,
    0x1FA54..=0x1FA57,
    0x1FA8A..=0x1FA8A,
    0x1FA8E..=0x1FA8E,
    0x1FAC8..=0x1FAC8,
    0x1FACD..=0x1FACD,
    0x1FAEA..=0x1FAEA,
    0x1FAEF..=0x1FAEF,
    0x1FBFA..=0x1FBFA,
];

pub(super) fn category(c: char) -> Option<Category> {
    let at = u32::from(c);
    // Nothing differs below the first of them, where almost all text is, or after the last.
    if at < *LETTER[0].start() || at > 0x33479 {
        return None;
    }
    [
        (UPPER, Category::UppercaseLetter),
        (LOWER, Category::LowercaseLetter),
        (DIGIT, Category::DecimalNumber),
        (LETTER, Category::OtherLetter),
        (PRINTED, Category::OtherSymbol),
    ]
    .into_iter()
    .find(|(ranges, _)| ranges.iter().any(|range| range.contains(&at)))
    .map(|(_, category)| category)
}

/// Whether this build lowercases `c` by a mapping that Go's tables do not have yet.
pub(super) fn no_lowercase(c: char) -> bool {
    matches!(u32::from(c), 0xA7DD | 0xA7E2 | 0xAB6C..=0xAB6D | 0x1DF40..=0x1DF7F)
}
