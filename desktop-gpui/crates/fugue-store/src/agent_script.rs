//! Letters of two scripts in one value (FUG-515): a letter that looks like one of another script cannot be seen, so it
//! is named in words. Accents are part of their script and say nothing. Not covered: letters that look alike inside one
//! script (full-width Latin among them) and signs that are no letters, such as a slash or a dot that is not the plain
//! one. Pure.
//!
//! Owner: the store crate. Callers: `agent_value.rs`.

use unicode_script::{Script, UnicodeScript};

/// The script a letter counts for; `None` for what every script shares. Japanese, Korean and Chinese are written with
/// several at once, so those count as one.
fn family(c: char) -> Option<Script> {
    match c.script() {
        // A letter that no script has, such as a mathematical one, is a look-alike of its own.
        Script::Common if c.is_alphabetic() && !c.is_ascii() && c.script_extension().is_common() => Some(Script::Common),
        Script::Common | Script::Inherited | Script::Unknown => None,
        Script::Hiragana | Script::Katakana | Script::Hangul | Script::Bopomofo => Some(Script::Han),
        script => Some(script),
    }
}

/// The first letter of `value` that is not Latin, named, where `value` and `other` together have letters of two
/// scripts: "the Cyrillic letter "р" (U+0440)".
pub(crate) fn foreign_letter(value: &str, other: &[&str]) -> Option<String> {
    let named = value.chars().find(|&c| family(c).is_some_and(|script| script != Script::Latin))?;
    let mut scripts = value.chars().chain(other.iter().flat_map(|text| text.chars())).filter_map(family);
    let first = scripts.next()?;
    scripts.any(|script| script != first).then(|| {
        let script = match named.script() {
            Script::Common => "unusual".to_owned(),
            script => script.full_name().replace('_', " "),
        };
        format!("the {script} letter \"{named}\" (U+{:04X})", u32::from(named))
    })
}

#[cfg(test)]
#[path = "agent_script_tests.rs"]
mod tests;
