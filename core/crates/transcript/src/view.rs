//! A display value: redacted, tabs widened and possibly shortened. The stored content is untouched.

use std::borrow::Cow;

use crate::text::{opaque_debug, prefix, suffix_from};

/// Masks protected values before any view is shortened.
pub trait Redactor: Send + Sync {
    /// `text` with every protected value masked.
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str>;
}

/// The display limit that applies to a content value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewKind {
    /// Message or other text: the head is kept.
    Text,
    /// Tool output: head and tail are kept.
    ToolOutput,
    /// A diff: a long one folds to its files.
    Diff,
}

/// One file of a folded diff.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq, Default)]
pub struct FileSummary {
    /// The `diff --git` line, empty for lines before the first one.
    pub header: String,
    /// Added lines.
    pub added: usize,
    /// Removed lines.
    pub removed: usize,
}

/// A redacted, possibly shortened display value.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq, Default)]
pub struct View {
    /// What is shown.
    pub text: String,
    /// Part of the content is left out.
    pub truncated: bool,
    /// The byte of `text` where the content was cut.
    pub cut_at: usize,
    /// How many bytes were left out.
    pub omitted_bytes: usize,
    /// The files of a folded diff.
    pub files: Vec<FileSummary>,
}

opaque_debug!(FileSummary, View);

const LIMIT: usize = 64 * 1024;
const MAX_DIFF_LINES: usize = 2000;

/// The display value of `content`.
pub fn build_view(kind: ViewKind, content: &str, redactor: &dyn Redactor) -> View {
    let text = redactor.redact(content).replace('\t', "    ");
    if kind == ViewKind::Diff {
        return diff_view(text);
    }
    if text.len() <= LIMIT {
        return View { text, ..View::default() };
    }
    if kind == ViewKind::ToolOutput {
        let head = prefix(&text, LIMIT / 2);
        let tail = suffix_from(&text, text.len() - LIMIT / 2);
        let omitted_bytes = text.len() - tail.len() - head.len();
        return View { text: format!("{head}{tail}"), truncated: true, cut_at: head.len(), omitted_bytes, files: Vec::new() };
    }
    let cut = prefix(&text, LIMIT);
    View { text: cut.to_string(), truncated: true, cut_at: cut.len(), omitted_bytes: text.len() - cut.len(), files: Vec::new() }
}

fn diff_view(text: String) -> View {
    if text.bytes().filter(|&b| b == b'\n').count() < MAX_DIFF_LINES {
        return View { text, ..View::default() };
    }
    let mut files: Vec<FileSummary> = Vec::new();
    for line in text.split('\n') {
        if line.starts_with("diff --git ") {
            files.push(FileSummary { header: line.to_string(), ..FileSummary::default() });
            continue;
        }
        if files.is_empty() {
            files.push(FileSummary::default());
        }
        let Some(file) = files.last_mut() else { continue };
        file.added += usize::from(line.starts_with('+') && !line.starts_with("+++"));
        file.removed += usize::from(line.starts_with('-') && !line.starts_with("---"));
    }
    View { truncated: true, files, ..View::default() }
}

/// Keeps the head and the tail of a payload within `limit` bytes, cut on characters. Gives the kept
/// bytes, whether any were dropped and the original size.
pub fn fit_storage(content: &[u8], limit: i64) -> (Vec<u8>, bool, usize) {
    let size = content.len();
    if usize::try_from(limit).is_ok_and(|limit| limit >= size) {
        return (content.to_vec(), false, size);
    }
    let limit = usize::try_from(limit).unwrap_or(0);
    if limit == 0 {
        return (Vec::new(), true, size);
    }
    // A UTF-8 continuation byte does not start a character.
    let inside = |i: usize| content.get(i).is_some_and(|&b| b & 0xc0 == 0x80);
    let mut head = limit / 2;
    while head > 0 && inside(head) {
        head -= 1;
    }
    // The tail takes what the cut head left of the limit.
    let mut tail = size - (limit - head);
    while tail < size && inside(tail) {
        tail += 1;
    }
    let mut out = content.get(..head).unwrap_or_default().to_vec();
    out.extend_from_slice(content.get(tail..).unwrap_or_default());
    (out, true, size)
}
