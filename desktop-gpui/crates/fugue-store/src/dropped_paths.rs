//! A dropped, picked or pasted file that is not an image or a PDF goes into the prompt as its path (FUG-689): what is
//! attached and what is named, how a path is written, and where it lands in the typed text. No content is read.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use crate::attach_read::{clean_name, media_type_of, Picked};

/// One gesture, split.
pub(crate) struct Sorted {
    /// Images and PDFs, which are attached.
    pub(crate) chips: Vec<Picked>,
    /// The other paths as they go into the prompt, one on a line, in the order given.
    pub(crate) paths: Option<String>,
    /// The first path that cannot be written as it is.
    pub(crate) refused: Option<String>,
}

pub(crate) fn sort(picked: Vec<Picked>) -> Sorted {
    let (mut chips, mut paths, mut refused) = (Vec::new(), Vec::new(), None);
    for picked in picked {
        match picked {
            Picked::Path(path) if !attaches(&path) => match written(&path) {
                Ok(path) => paths.push(path),
                Err(why) => {
                    refused.get_or_insert(why);
                }
            },
            chip => chips.push(chip),
        }
    }
    Sorted { chips, paths: (!paths.is_empty()).then(|| paths.join("\n")), refused }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// An image or a PDF by its name, as the host judges it. A folder is named whatever it is called: the look is at the
/// entry only, and only for such a name.
fn attaches(path: &Path) -> bool {
    !media_type_of(&clean_name(&file_name(path))).is_empty() && !std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// A character that would not be seen as itself: a control, a bidi mark or a character with no width. The two selectors
/// that only choose how an emoji looks are let through, and a space of any width is quoted instead.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0d}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// The path as it goes into the prompt, or why it cannot. It is never changed, only quoted.
fn written(path: &Path) -> Result<String, String> {
    let why = match path.to_str() {
        None => "is not valid UTF-8 text",
        Some(text) if text.chars().any(hidden) => "has hidden or control characters",
        Some(text) => return Ok(quoted(text)),
    };
    let name: String = file_name(path).chars().filter(|c| !hidden(*c)).collect();
    Err(format!("\"{}\" was not added: its path {why}. Rename it and add it again.", clean_name(&name)))
}

/// Bare when nothing in it could split or end it. Else in single quotes, which take every character as it is, or, for a
/// path with a single quote, in double quotes with a backslash before what a shell would read there.
fn quoted(path: &str) -> String {
    let splits = |c: char| c.is_whitespace() || (c.is_ascii_punctuation() && !"/._-+,%=:@~".contains(c));
    if !path.chars().any(splits) {
        return path.to_owned();
    }
    if !path.contains('\'') {
        return format!("'{path}'");
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// What replaces `selection` of `value` to put `paths` there: apart from the words around them, with a space after them
/// at the end of the text, so the next word can be typed at once.
pub fn spaced_paths(value: &str, selection: Range<usize>, paths: &str) -> String {
    let before = value.get(..selection.start).and_then(|before| before.chars().next_back());
    let after = value.get(selection.end..).and_then(|after| after.chars().next());
    let lead = if before.is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
    let trail = if after.is_some_and(char::is_whitespace) { "" } else { " " };
    format!("{lead}{paths}{trail}")
}

/// Paths chosen for a draft that the view that asked no longer shows. A view that shows the draft takes them, once.
#[derive(Default)]
pub(crate) struct LatePaths(HashMap<String, String>);

impl LatePaths {
    pub(crate) fn hold(&mut self, key: &str, paths: &str) {
        let held = self.0.entry(key.to_owned()).or_default();
        if !held.is_empty() {
            held.push('\n');
        }
        held.push_str(paths);
    }

    pub(crate) fn take(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }
}

#[cfg(test)]
#[path = "dropped_paths_tests.rs"]
mod tests;
