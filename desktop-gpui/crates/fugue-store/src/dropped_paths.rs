//! A dropped, picked or pasted file that is not an image or a PDF goes by its path alone (FUG-689, FUG-704): what is
//! attached and what is named, which paths are refused, and how one is written into a text. No content is read.

use std::path::Path;

use fugue_hostlink::{PathRef, MAX_CHECK_FILES};

use crate::attach_model::{FileSource, Offered};
use crate::attach_read::{clean_name, hidden, inspect, media_type_of, Picked};

/// One gesture, looked at, in the order given: the images and PDFs opened and the rest named by its path, as many as
/// one prompt can take.
#[derive(Default)]
pub(crate) struct Looked {
    pub(crate) files: Vec<Result<Offered, String>>,
    /// There were more.
    pub(crate) over: bool,
}

/// Looks at the file system, so never on the UI thread.
pub(crate) fn look(mut picked: Vec<Picked>) -> Looked {
    let over = picked.len() > MAX_CHECK_FILES;
    picked.truncate(MAX_CHECK_FILES);
    let files = picked.into_iter().map(|picked| match picked {
        Picked::Path(path) if !attaches(&path) => named(&path),
        attached => inspect(attached),
    });
    Looked { files: files.collect(), over }
}

/// A file or folder that goes by its path: nothing of it is opened.
fn named(path: &Path) -> Result<Offered, String> {
    let line = written(path)?;
    let meta = std::fs::metadata(path).ok();
    let folder = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
    let size = meta.filter(|m| m.is_file()).map_or(0, |m| m.len());
    let reference = PathRef { path: path.to_string_lossy().into_owned(), line, folder, size };
    // The host takes the last part of the path as it is, a name of only spaces too.
    let text = &reference.path;
    let last = text.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    let name = if last.is_empty() { text } else { last }.to_owned();
    Ok(Offered { name, media_type: String::new(), size, source: FileSource::Named(reference) })
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// An image or a PDF by its name, as the host judges it. A folder is named whatever it is called.
fn attaches(path: &Path) -> bool {
    !media_type_of(&clean_name(&file_name(path))).is_empty() && !std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether the CLI could read an `@` of `path` as a mention of another file, whose content it would then put in the
/// prompt: quotes do not stop it. An `@` is let through only inside a word, as in `node_modules/@types`, and not at
/// the end, where a closing quote would follow it. The host has the same rule.
fn mentions(path: &str) -> bool {
    let inside = |c: char| c.is_alphanumeric() || "/._-+=".contains(c);
    let mut before = None;
    path.chars().any(|c| {
        let opens = c == '@' && !before.is_some_and(inside);
        before = Some(c);
        opens
    }) || path.ends_with('@')
        || path.contains("@\"")
}

/// The path as it goes into a text, or why it cannot go at all. It is never changed, only quoted.
fn written(path: &Path) -> Result<String, String> {
    let left_out = |why: &str| Err(format!("\"{}\" was not added: {why}", clean_name(&file_name(path))));
    let Some(text) = path.to_str() else {
        return left_out("its path is not valid UTF-8 text. Rename the file or its folder.");
    };
    if !path.is_absolute() {
        return left_out("it has no full path.");
    }
    // The two joiners are part of Persian names and of joined emoji; the host takes them too.
    if text.chars().any(|c| hidden(c) && !matches!(c, '\u{200c}' | '\u{200d}')) {
        return left_out("its path has hidden or control characters. Rename the file or its folder.");
    }
    let line = quoted(text);
    // Quoting can put a quote right after an `@`.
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

#[cfg(test)]
#[path = "dropped_paths_tests.rs"]
mod tests;
