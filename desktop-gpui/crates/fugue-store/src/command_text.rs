//! The words under the caret that open a composer menu (FUG-579) and the edits a pick makes. Pure text, the part the host
//! leaves to the client. Every index is a UTF-8 byte offset on a character boundary, which is what the Kit input's caret is.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    /// `/word`: the host's command menu.
    Slash,
    /// `@word`: the workspace's files and folders.
    Mention,
}

/// The word at the caret that a menu opens for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub kind: MenuKind,
    /// The byte of the `/` or `@`.
    pub start: usize,
    /// Just past the word: the next whitespace, or the end of the text.
    pub end: usize,
    /// What stands between the sign and the caret.
    pub query: String,
}

/// The word under `caret`, when it starts with `/` or `@` at the start of the text or right after whitespace and the caret
/// is past the sign. A `/` word with a second `/` before the caret is a path, not a command; an `@` word with a `..` segment
/// is not searched.
pub fn word_at(text: &str, caret: usize) -> Option<Word> {
    if caret == 0 || caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let start = text[..caret].char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
    let kind = match text[start..caret].chars().next()? {
        '/' => MenuKind::Slash,
        '@' => MenuKind::Mention,
        _ => return None,
    };
    let query = &text[start + 1..caret];
    let refused = match kind {
        MenuKind::Slash => query.contains('/'),
        MenuKind::Mention => query.split('/').any(|segment| segment == ".."),
    };
    if refused {
        return None;
    }
    let end = text[caret..].find(char::is_whitespace).map_or(text.len(), |i| caret + i);
    Some(Word { kind, start, end, query: query.to_owned() })
}

/// `dir/sub/needle` as the folder to list and what to look for in it. Leading slashes are dropped.
pub fn split_mention(query: &str) -> (&str, &str) {
    let query = query.trim_start_matches('/');
    query.rsplit_once('/').map_or(("", query), |(dir, needle)| (dir.trim_end_matches('/'), needle))
}

/// What a pick does to the text: `range` is replaced by `insert` and the caret goes to `caret`. Nothing is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: String,
    pub caret: usize,
}

/// Replaces the whole word with `/name ` or `@path `, the caret after the space; a space already there is not doubled.
pub fn word_edit(text: &str, word: &Word, replacement: &str) -> Edit {
    let spaced = text[word.end..].starts_with(' ');
    let insert = if spaced { replacement.to_owned() } else { format!("{replacement} ") };
    Edit { range: word.start..word.end, insert, caret: word.start + replacement.len() + 1 }
}

/// Replaces the word with `@path/`, the caret after the slash, so the menu goes on browsing inside.
pub fn folder_edit(word: &Word, path: &str) -> Edit {
    let insert = format!("@{path}/");
    let caret = word.start + insert.len();
    Edit { range: word.start..word.end, insert, caret }
}

/// A name that may be listed and inserted: not empty and with no control character or line separator.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

#[cfg(test)]
#[path = "command_text_tests.rs"]
mod tests;
