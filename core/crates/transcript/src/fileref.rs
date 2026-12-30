//! Which text names a file, with the line or range it points at, and how a user's `@mention` reads.
//! It only decides what looks like a path; whether the path exists and may be read is the
//! workspace's call. A path found here is untrusted data.

use std::sync::LazyLock;

use regex::Regex;

use crate::text::opaque_debug;

/// The longest code span read as a file reference.
const MAX_FILE_REF_TEXT: usize = 512;

static FILE_REF: LazyLock<Option<Regex>> = LazyLock::new(|| {
    // A path with a directory part (relative, `./`, `../`, `~/` or absolute) ending in a file with
    // an extension, or a bare file name.
    let segment = r"[0-9A-Za-z_.@+()\[\]-]+";
    let file = format!(r"{segment}\.[A-Za-z0-9]{{1,10}}");
    // A file right in the home folder has no other directory part.
    let directory = format!(r"(?:(?:~|\.{{1,2}})?/)?(?:{segment}/)+{file}|~/{file}");
    let bare = r"[0-9A-Za-z_-][0-9A-Za-z_.-]{0,59}\.[A-Za-z]{1,6}";
    Regex::new(&format!(r"^({directory}|{bare})(?::([0-9]+)(?:-([0-9]+)|:[0-9]+)?)?$")).ok()
});

static MENTION_PATH: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(?:~/|\.{0,2}/)?[0-9A-Za-z_.@+()\[\]-]+(?:/[0-9A-Za-z_.@+()\[\]-]*)*$").ok());

/// A file named in text, with the line (and the end of a range) it points at; 0 is none.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq, Default)]
pub struct FileRef {
    /// The path as written.
    pub path: String,
    /// The first line.
    pub line: i64,
    /// The last line of a range.
    pub line_end: i64,
    /// An `@mention` that ends in a slash.
    pub folder: bool,
}

/// An `@path` in a user's message: its byte range in the text, the `@` included, and what it names.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq, Eq)]
pub struct Mention {
    /// The byte of the `@`.
    pub start: usize,
    /// The byte after the path.
    pub end: usize,
    /// What it names.
    #[cfg_attr(test, serde(flatten))]
    pub file: FileRef,
}

opaque_debug!(FileRef, Mention);

fn number(text: &str) -> Option<i64> {
    text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse().ok()).flatten()
}

/// `270` or `270-285`; an inverted range keeps its first line only.
fn line_spec(spec: &str) -> (i64, i64) {
    let (first, last) = spec.split_once('-').unwrap_or((spec, ""));
    if spec.ends_with('-') {
        return (0, 0);
    }
    let Some(line) = number(first) else { return (0, 0) };
    if !last.bytes().all(|b| b.is_ascii_digit()) {
        return (0, 0);
    }
    let end = number(last).unwrap_or(0);
    (line, if end > line { end } else { 0 })
}

/// Reads a code span that names a file, as `path` with an optional `:line`, `:start-end` or
/// `:line:column`; `None` for any other code.
pub fn parse_file_ref(code: &str) -> Option<FileRef> {
    let text = code.trim();
    if text.len() > MAX_FILE_REF_TEXT || text.contains("://") {
        return None;
    }
    let found = FILE_REF.as_ref()?.captures(text)?;
    let path = found.get(1)?.as_str();
    // A dotted word that is not a file: a Latin abbreviation.
    if ["e.g", "i.e", "etc", "vs", "a.k.a"].iter().any(|word| path.eq_ignore_ascii_case(word)) {
        return None;
    }
    let mut file = FileRef { path: path.to_string(), ..FileRef::default() };
    if let Some(first) = found.get(2) {
        let mut lines = first.as_str().to_string();
        if let Some(last) = found.get(3) {
            lines.push('-');
            lines.push_str(last.as_str());
        }
        (file.line, file.line_end) = line_spec(&lines);
    }
    Some(file)
}

/// A link target as its path and the lines it points at, written `:12`, `:12-20`, `:12:5` (a line and a column),
/// `#L12` or `#L12-L20`; 0 is none. Another `#part` is cut off.
pub fn split_link(target: &str) -> (&str, i64, i64) {
    let (path, fragment) = target.split_once('#').unwrap_or((target, ""));
    let (mut path, mut suffix) = split_line(path);
    // A number after the line is a column, which nothing here uses.
    if !suffix.is_empty() && !suffix.contains('-') {
        let (before, lines) = split_line(path);
        if !lines.is_empty() {
            (path, suffix) = (before, lines);
        }
    }
    let anchor = fragment.strip_prefix('L').map(|lines| lines.replace("-L", "-")).unwrap_or_default();
    let (line, line_end) = line_spec(if line_spec(&anchor).0 != 0 { &anchor } else { suffix });
    (path, line, line_end)
}

/// Reads a markdown link target that names a file, as [`parse_file_ref`] does a code span.
pub fn parse_link_file(target: &str) -> Option<FileRef> {
    let (path, line, line_end) = split_link(target);
    // `/notes.md` has no directory to make it a path in code, where `/help` is a command; a link target says
    // that it is one.
    let at_the_top = path.strip_prefix('/').filter(|name| !name.contains('/') && parse_file_ref(name).is_some());
    let path = match at_the_top {
        Some(_) => path.to_owned(),
        None => parse_file_ref(path)?.path,
    };
    Some(FileRef { path, line, line_end, folder: false })
}

/// The punctuation that ends a sentence, not a mention.
fn without_punctuation(word: &str) -> &str {
    word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'])
}

/// A trailing `:12` or `:12-20`.
fn split_line(word: &str) -> (&str, &str) {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    match word.rsplit_once(':') {
        Some((body, spec)) if spec.split_once('-').map_or_else(|| digits(spec), |(a, b)| digits(a) && digits(b)) => (body, spec),
        _ => (word, ""),
    }
}

/// A file name's extension of one to ten letters or digits.
fn has_extension(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| (1..=10).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The word after an `@`: a file or a folder, never a person (`@alice`) or a URL.
fn mention_at(word: &str) -> Option<FileRef> {
    let (body, spec) = split_line(without_punctuation(word));
    if body.is_empty() || body.contains("://") || !MENTION_PATH.as_ref()?.is_match(body) {
        return None;
    }
    let folder = body.ends_with('/');
    let path = body.strip_suffix('/').unwrap_or(body);
    // A path has a directory part or an extension.
    if path.is_empty() || !folder && !path.contains('/') && !has_extension(path) {
        return None;
    }
    let (line, line_end) = line_spec(spec);
    Some(FileRef { path: path.to_string(), line, line_end, folder })
}

/// The `@path` mentions of `text`. `@` counts only at the start of a word, so an e-mail address stays
/// text. At most `limit` are returned; the flag says the text held others.
pub fn find_mentions(text: &str, limit: usize) -> (Vec<Mention>, bool) {
    let bytes = text.as_bytes();
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c);
    let mut found = Vec::new();
    for (start, _) in text.match_indices('@') {
        if start > 0 && !bytes.get(start - 1).is_some_and(|&b| space(b)) {
            continue;
        }
        let rest = text.get(start + 1..).unwrap_or("");
        let end = rest.bytes().position(|b| space(b) || b == b'@').unwrap_or(rest.len());
        let word = rest.get(..end).unwrap_or("");
        let Some(file) = mention_at(word) else { continue };
        if found.len() >= limit {
            return (found, true);
        }
        found.push(Mention { start, end: start + 1 + without_punctuation(word).len(), file });
    }
    (found, false)
}
