//! A dropped, picked or pasted file that is not an image or a PDF goes into the prompt as its path (FUG-689): what is
//! attached and what is named, how a path is written, and where it lands in the typed text. No content is read.

use std::ops::Range;
use std::path::Path;

use fugue_hostlink::MAX_CHECK_FILES;

use crate::attach_model::Offered;
use crate::attach_read::{clean_name, hidden, inspect, media_type_of, Picked};

/// One gesture, split.
pub(crate) struct Sorted {
    /// Images and PDFs, which are attached.
    pub(crate) chips: Vec<Picked>,
    /// The other paths.
    pub(crate) named: Option<Named>,
    /// The first path left out, and why.
    pub(crate) refused: Option<String>,
}

/// The paths of one gesture that go into the prompt.
#[derive(Debug, PartialEq, Eq)]
pub struct Named {
    /// As they are written there, one on a line, in the order given.
    pub text: String,
    pub count: usize,
}

/// One gesture, looked at: the images and PDFs opened, as many as one prompt can take.
#[derive(Default)]
pub(crate) struct Looked {
    pub(crate) files: Vec<Result<Offered, String>>,
    /// There were more.
    pub(crate) over: bool,
    pub(crate) named: Option<Named>,
    pub(crate) refused: Option<String>,
}

/// Looks at the file system, so never on the UI thread.
pub(crate) fn look(picked: Vec<Picked>) -> Looked {
    let Sorted { mut chips, named, refused } = sort(picked);
    let over = chips.len() > MAX_CHECK_FILES;
    chips.truncate(MAX_CHECK_FILES);
    Looked { files: chips.into_iter().map(inspect).collect(), over, named, refused }
}

/// Looks at the file system, so never on the UI thread.
pub(crate) fn sort(picked: Vec<Picked>) -> Sorted {
    let (mut chips, mut lines, mut refused) = (Vec::new(), Vec::new(), None);
    for picked in picked {
        match picked {
            Picked::Path(path) if !attaches(&path) => match written(&path) {
                Ok(line) => lines.push(line),
                Err(why) => {
                    refused.get_or_insert(why);
                }
            },
            chip => chips.push(chip),
        }
    }
    let named = (!lines.is_empty()).then(|| Named { text: lines.join("\n"), count: lines.len() });
    Sorted { chips, named, refused }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// An image or a PDF by its name, as the host judges it. A folder is named whatever it is called.
fn attaches(path: &Path) -> bool {
    !media_type_of(&clean_name(&file_name(path))).is_empty() && !std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether the CLI could read an `@` of `path` as a mention of another file, whose content it would then put in the
/// prompt: quotes do not stop it. An `@` is let through only inside a word, as in `node_modules/@types`.
fn mentions(path: &str) -> bool {
    let inside = |c: char| c.is_alphanumeric() || "/._-+=".contains(c);
    let mut before = None;
    path.chars().any(|c| {
        let opens = c == '@' && !before.is_some_and(inside);
        before = Some(c);
        opens
    }) || path.contains("@\"")
}

/// The path as it goes into the prompt, or why it cannot. It is never changed, only quoted.
fn written(path: &Path) -> Result<String, String> {
    let left_out = |why: &str| Err(format!("\"{}\" was not added: {why}", clean_name(&file_name(path))));
    let Some(text) = path.to_str() else {
        return left_out("its path is not valid UTF-8 text. Rename the file or its folder.");
    };
    if text.chars().any(hidden) {
        return left_out("its path has hidden or control characters. Rename the file or its folder.");
    }
    let line = quoted(text);
    // The closing quote of a path that ends in `@` makes a mention too.
    if mentions(text) || line.contains("@\"") {
        return left_out("the CLI could read the \"@\" in its path as another file to include. Rename the file or its folder.");
    }
    // The drop list of X11 is cut at 4096 bytes, so its last path can be a piece of one.
    if path.symlink_metadata().is_err() {
        return left_out("there is nothing at its path. Add it again, with fewer files at once.");
    }
    Ok(line)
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

#[cfg(test)]
#[path = "dropped_paths_tests.rs"]
mod tests;
