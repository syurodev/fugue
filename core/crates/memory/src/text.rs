//! Text as Go's `unicode`, `strings` and `strconv` packages see it. Search, the language check and
//! the tool answers must treat a character as the Go host does (`testdata/unicode.json` is written
//! by the Go code and replayed over every character).

use std::fmt::Write as _;

use unicode_general_category::{get_general_category, GeneralCategory as Category};

/// Where Go's Unicode 17 tables differ from the ones of this build.
mod newer;

pub(crate) fn category(c: char) -> Category {
    newer::category(c).unwrap_or_else(|| get_general_category(c))
}

/// `unicode.IsLetter`.
pub(crate) fn is_letter(c: char) -> bool {
    matches!(
        category(c),
        Category::UppercaseLetter
            | Category::LowercaseLetter
            | Category::TitlecaseLetter
            | Category::ModifierLetter
            | Category::OtherLetter
    )
}

/// `unicode.IsDigit`: decimal digits only.
pub(crate) fn is_digit(c: char) -> bool {
    category(c) == Category::DecimalNumber
}

/// `unicode.IsLower`.
pub(crate) fn is_lower(c: char) -> bool {
    category(c) == Category::LowercaseLetter
}

/// `unicode.IsUpper`.
pub(crate) fn is_upper(c: char) -> bool {
    category(c) == Category::UppercaseLetter
}

/// `strconv.IsPrint`.
pub fn is_print(c: char) -> bool {
    c == ' '
        || !matches!(
            category(c),
            Category::Control
                | Category::Format
                | Category::Surrogate
                | Category::PrivateUse
                | Category::Unassigned
                | Category::SpaceSeparator
                | Category::LineSeparator
                | Category::ParagraphSeparator
        )
}

/// `unicode.Is(unicode.Cf, c)`: a format character, such as a bidi override.
pub fn is_format(c: char) -> bool {
    category(c) == Category::Format
}

/// `unicode.ToLower`: one character to one character.
pub(crate) fn lower_char(c: char) -> char {
    // The full mapping of U+0130 is two characters; the simple one is `i`.
    if c == '\u{130}' {
        return 'i';
    }
    if newer::no_lowercase(c) {
        return c;
    }
    c.to_lowercase().next().unwrap_or(c)
}

/// `strings.ToLower`: every character by itself, so the result has as many characters.
pub(crate) fn lower(text: &str) -> String {
    text.chars().map(lower_char).collect()
}

/// `strings.FieldsFunc`: the non-empty runs between the characters `separator` accepts.
pub(crate) fn fields_by(text: &str, separator: impl Fn(char) -> bool) -> impl Iterator<Item = &str> {
    text.split(separator).filter(|part| !part.is_empty())
}

/// `strings.TrimSpace(text) == ""`.
pub(crate) fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// `strconv.Quote`, Go's `%q`.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if is_print(c) => out.push(c),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0b' => out.push_str("\\v"),
            c => {
                let code = u32::from(c);
                // Writing to a string cannot fail.
                let _ = match code {
                    0..=0x1f | 0x7f => write!(out, "\\x{code:02x}"),
                    0..=0xffff => write!(out, "\\u{code:04x}"),
                    _ => write!(out, "\\U{code:08x}"),
                };
            }
        }
    }
    out.push('"');
    out
}
