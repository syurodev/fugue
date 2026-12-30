//! The files a message names (FUG-496). The host read the text and listed each one (`file_refs` of the item's
//! annotations); the client opens only those and never reads a path out of the text itself.
//!
//! A code span has no click of its own in the Markdown view, so a listed one is wrapped in a link with a private
//! scheme that holds only its number in the host's list. A link written with that scheme in the message itself is one
//! the host listed as a link, and is refused.

use std::sync::Arc;

use gpui::App;

use fugue_store::{TranscriptRowSpec, TranscriptTextAnnotations};

const SCHEME: &str = "fugue-file:";

/// A file to show, with the lines to mark, 1-based.
#[derive(Clone, PartialEq, Eq)]
pub struct FileTarget {
    pub path: String,
    pub line: Option<u32>,
    pub line_end: Option<u32>,
}

impl FileTarget {
    /// `line` and `line_end` as the host sends them, where 0 is none.
    pub fn new(path: &str, line: u64, line_end: u64) -> Self {
        let kept = |line: u64| u32::try_from(line).ok().filter(|line| *line > 0);
        Self { path: path.to_owned(), line: kept(line), line_end: kept(line_end) }
    }

    /// The path with its lines, as a tooltip says it.
    pub fn label(&self) -> String {
        match (self.line, self.line_end) {
            (Some(line), Some(end)) => format!("{}:{line}-{end}", self.path),
            (Some(line), None) => format!("{}:{line}", self.path),
            _ => self.path.clone(),
        }
    }
}

/// Hands a file to whoever shows files.
pub type OpenFile = Arc<dyn Fn(FileTarget, &mut App) + Send + Sync>;

fn notes(spec: &TranscriptRowSpec) -> Option<&TranscriptTextAnnotations> {
    spec.annotations.as_ref()
}

/// The file behind a link's destination, if the host listed it as one.
pub fn target(spec: &TranscriptRowSpec, url: &str) -> Option<FileTarget> {
    let notes = notes(spec)?;
    let written = notes.links.iter().any(|link| link.url == url);
    let file = match url.strip_prefix(SCHEME) {
        Some(number) if !written => notes.file_refs.get(number.parse::<usize>().ok()?).filter(|file| file.kind == "code"),
        Some(_) => None,
        None => notes.file_refs.iter().find(|file| file.kind == "link" && file.text == url),
    }?;
    (!file.path.is_empty()).then(|| FileTarget::new(&file.path, file.line, file.line_end))
}

/// The bytes of the whole code span around the content at `start..end`, backticks included.
fn span(source: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let before = source.get(..start)?.trim_end_matches(' ');
    let open = before.trim_end_matches('`');
    let ticks = before.len() - open.len();
    let after = source.get(end..)?.trim_start_matches(' ');
    let closing = after.len() - after.trim_start_matches('`').len();
    (ticks > 0 && ticks == closing).then(|| (open.len(), source.len() - after.len() + ticks))
}

/// True when `at` stands in the words of a link or an image, which cannot hold another link.
fn in_link(source: &str, at: usize) -> bool {
    let line = source.get(..at).and_then(|before| before.rsplit('\n').next()).unwrap_or_default();
    let open = line.chars().fold(0_i32, |open, c| match c {
        '[' => open + 1,
        ']' => (open - 1).max(0),
        _ => open,
    });
    open > 0
}

/// `source` with every code span the host listed as a file made a link; `None` when there is none.
pub fn linked(source: &str, spec: &TranscriptRowSpec) -> Option<String> {
    let notes = notes(spec)?;
    let mut out = String::new();
    let mut done = 0;
    // The host lists them in order of their start.
    for (number, file) in notes.file_refs.iter().enumerate().filter(|(_, file)| file.kind == "code") {
        let (start, end) = (file.start as usize, file.end as usize);
        // A range that does not hold the listed text belongs to another revision of the message.
        if source.get(start..end) != Some(file.text.as_str()) {
            continue;
        }
        let Some((open, close)) = span(source, start, end).filter(|(open, _)| *open >= done && !in_link(source, *open)) else {
            continue;
        };
        out.push_str(source.get(done..open)?);
        out.push('[');
        out.push_str(source.get(open..close)?);
        out.push_str(&format!("]({SCHEME}{number})"));
        done = close;
    }
    if done == 0 {
        return None;
    }
    out.push_str(source.get(done..)?);
    Some(out)
}

#[cfg(test)]
#[path = "file_refs_tests.rs"]
mod tests;
