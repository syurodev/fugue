//! A dropped, picked or pasted file that is not an image or a PDF goes into the prompt as its path (FUG-689): what is
//! attached and what is named, how a path is written, and where it lands in the typed text. No content is read.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::WindowId;

use crate::attach_read::{clean_name, hidden, media_type_of, Picked};

/// The drafts that can wait for their paths at once, and the paths one can hold.
const MAX_LATE_DRAFTS: usize = 16;
const MAX_LATE_PATHS: usize = 256;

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
    /// The same ones, to be added again should the draft be shown nowhere now.
    pub paths: Vec<PathBuf>,
}

/// Looks at the file system, so never on the UI thread.
pub(crate) fn sort(picked: Vec<Picked>) -> Sorted {
    let (mut chips, mut lines, mut paths, mut refused) = (Vec::new(), Vec::new(), Vec::new(), None);
    for picked in picked {
        match picked {
            Picked::Path(path) if !attaches(&path) => match written(&path) {
                Ok(line) => {
                    lines.push(line);
                    paths.push(path);
                }
                Err(why) => {
                    refused.get_or_insert(why);
                }
            },
            chip => chips.push(chip),
        }
    }
    let named = (!paths.is_empty()).then(|| Named { text: lines.join("\n"), paths });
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
    let left_out = |why: &str| {
        let name: String = file_name(path).chars().filter(|c| !hidden(*c)).collect();
        Err(format!("\"{}\" was not added: {why}", clean_name(&name)))
    };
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

/// Files chosen in the dialog for a draft that the view that asked no longer shows. Only their paths are held, until a
/// view of the window that asked shows the draft.
#[derive(Default)]
pub(crate) struct LateFiles(Vec<Late>);

struct Late {
    key: String,
    window: WindowId,
    paths: Vec<PathBuf>,
    cut: bool,
}

/// What a view takes over.
#[derive(Debug, PartialEq, Eq)]
pub struct LatePaths {
    pub paths: Vec<PathBuf>,
    /// Some were past the bound and are gone.
    pub cut: bool,
}

impl LateFiles {
    pub(crate) fn hold(&mut self, key: &str, window: WindowId, paths: Vec<PathBuf>) {
        let at = self.0.iter().position(|l| l.key == key && l.window == window).unwrap_or_else(|| {
            if self.0.len() >= MAX_LATE_DRAFTS {
                self.0.remove(0);
            }
            self.0.push(Late { key: key.to_owned(), window, paths: Vec::new(), cut: false });
            self.0.len() - 1
        });
        let late = &mut self.0[at];
        late.paths.extend(paths);
        late.cut |= late.paths.len() > MAX_LATE_PATHS;
        late.paths.truncate(MAX_LATE_PATHS);
    }

    /// The paths of `key` for a view in `window`: those asked for there, and those of a window that is closed.
    pub(crate) fn take(&mut self, key: &str, window: WindowId, open: &[WindowId]) -> Option<LatePaths> {
        let mine = |l: &Late| l.key == key && (l.window == window || !open.contains(&l.window));
        let (taken, kept): (Vec<Late>, Vec<Late>) = std::mem::take(&mut self.0).into_iter().partition(mine);
        self.0 = kept;
        let cut = taken.iter().any(|l| l.cut);
        let paths: Vec<PathBuf> = taken.into_iter().flat_map(|l| l.paths).collect();
        (!paths.is_empty()).then_some(LatePaths { paths, cut })
    }

    /// The draft was sent, or it or its session is gone.
    pub(crate) fn forget(&mut self, key: &str) {
        self.0.retain(|l| l.key != key);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
#[path = "dropped_paths_tests.rs"]
pub(crate) mod tests;
