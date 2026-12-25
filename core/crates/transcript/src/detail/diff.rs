//! The unified diff of an opened edit row: files, hunks and lines with their old and new numbers. A
//! hunk header's counts say where the hunk ends, so a content line that starts with `++` or `--` is
//! content. The text is untrusted data; nothing here follows a path.

use std::sync::LazyLock;

use regex::Regex;

use crate::text::opaque_debug;

/// How a diff line changed the file; it serializes as the host's number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiffLineKind {
    /// Unchanged.
    Context = 1,
    /// Added.
    Add = 2,
    /// Removed.
    Del = 3,
}

#[cfg(test)]
impl serde::Serialize for DiffLineKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

/// One line of a hunk without its marker. The line numbers are 1-based; 0 is none.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, PartialEq)]
#[allow(missing_docs)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub old_line: i64,
    pub new_line: i64,
}

/// One `@@ -a,b +c,d @@` block. A diff without hunk headers has one hunk with an empty header.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DiffHunk {
    pub header: String,
    pub old_start: i64,
    pub new_start: i64,
    pub lines: Vec<DiffLine>,
}

/// One file of a diff; `old_path` is set only when the file was renamed.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
#[allow(missing_docs)]
pub struct DiffFile {
    pub path: String,
    pub old_path: String,
    pub added: i64,
    pub removed: i64,
    pub hunks: Vec<DiffHunk>,
}

opaque_debug!(DiffLine, DiffHunk, DiffFile);

static HUNK_HEADER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^@@ -([0-9]+)(?:,([0-9]+))? \+([0-9]+)(?:,([0-9]+))? @@").ok());

struct Hunk {
    old_start: i64,
    new_start: i64,
    old_count: i64,
    new_count: i64,
}

/// A hostile header's number is capped, so it cannot overflow.
fn clamp(text: &str) -> i64 {
    const LIMIT: i64 = 1 << 30;
    text.parse().ok().filter(|&value| value <= LIMIT).unwrap_or(LIMIT)
}

fn hunk_header(line: &str) -> Option<Hunk> {
    if !line.starts_with("@@ -") {
        return None;
    }
    let found = HUNK_HEADER.as_ref()?.captures(line)?;
    let number = |group: usize| found.get(group).map(|m| clamp(m.as_str()));
    Some(Hunk { old_start: number(1)?, old_count: number(2).unwrap_or(1), new_start: number(3)?, new_count: number(4).unwrap_or(1) })
}

#[derive(Default)]
struct Reader {
    /// The last file is the open one.
    files: Vec<DiffFile>,
    /// The open file has an open hunk: its last.
    hunk_open: bool,
    /// The lines the open hunk still owes, by its header's counts.
    old_left: i64,
    new_left: i64,
    old_line: i64,
    new_line: i64,
    /// The paths of a `---` and a `rename from` line, until `+++` names the file.
    pending_old: String,
    rename_from: String,
    expect_plus: bool,
    /// The open hunk has no header to end it: every changed line is read.
    loose: bool,
}

/// Reads a unified diff. `fallback_path` names the file of a diff that carries no header of its own.
/// It returns no file when the text holds no hunk and no changed line.
pub fn parse_unified_diff(text: &str, fallback_path: &str) -> Vec<DiffFile> {
    let mut reader = Reader::default();
    let mut lines = text.strip_suffix('\n').unwrap_or(text).split('\n').peekable();
    while let Some(raw) = lines.next() {
        reader.line(raw.strip_suffix('\r').unwrap_or(raw), lines.peek().copied().unwrap_or(""));
    }
    let mut files = reader.files;
    files.retain(|file| !file.hunks.is_empty());
    for file in files.iter_mut().filter(|file| file.path.is_empty()) {
        file.path = fallback_path.to_string();
    }
    files
}

impl Reader {
    fn start_file(&mut self) {
        self.files.push(DiffFile::default());
        (self.hunk_open, self.old_left, self.new_left, self.loose) = (false, 0, 0, false);
    }

    fn file_has_hunks(&self) -> bool {
        self.files.last().is_some_and(|file| !file.hunks.is_empty())
    }

    fn line(&mut self, raw: &str, next: &str) {
        if (self.old_left > 0 || self.new_left > 0) && self.content(raw) {
            return;
        }
        if let Some(hunk) = hunk_header(raw) {
            return self.open_hunk(raw, &hunk);
        }
        if !self.header(raw, next) {
            self.loosely(raw);
        }
    }

    /// A diff without hunk headers: every `+`/`-` line is a change, and once one was read a context
    /// line is too.
    fn loosely(&mut self, raw: &str) {
        if raw.is_empty() || (self.hunk_open && !self.loose) {
            return;
        }
        if raw.starts_with(['+', '-']) || (self.loose && raw.starts_with(' ')) {
            self.ensure_hunk();
            self.content_line(raw);
        }
    }

    /// A line inside a hunk. `false` when it cannot be content, which ends the hunk early.
    fn content(&mut self, raw: &str) -> bool {
        if raw.starts_with('\\') {
            return true;
        }
        if raw.is_empty() {
            // Some tools strip the trailing space of an empty context line.
            self.content_line(" ");
            return true;
        }
        if raw.starts_with(['+', '-', ' ']) {
            self.content_line(raw);
            return true;
        }
        (self.old_left, self.new_left) = (0, 0);
        false
    }

    /// `raw` starts with `+`, `-` or a space.
    fn content_line(&mut self, raw: &str) {
        let Some(file) = self.files.last_mut() else { return };
        let (kind, mut old_line, mut new_line) = match raw.as_bytes().first() {
            Some(b'+') => {
                let line = (DiffLineKind::Add, 0, self.new_line);
                (self.new_line, self.new_left) = (self.new_line.saturating_add(1), self.new_left - 1);
                file.added += 1;
                line
            }
            Some(b'-') => {
                let line = (DiffLineKind::Del, self.old_line, 0);
                (self.old_line, self.old_left) = (self.old_line.saturating_add(1), self.old_left - 1);
                file.removed += 1;
                line
            }
            _ => {
                let line = (DiffLineKind::Context, self.old_line, self.new_line);
                (self.old_line, self.old_left) = (self.old_line.saturating_add(1), self.old_left - 1);
                (self.new_line, self.new_left) = (self.new_line.saturating_add(1), self.new_left - 1);
                line
            }
        };
        // A hunk that outruns its header's counts goes on until a real header.
        self.loose = self.loose || (self.old_left <= 0 && self.new_left <= 0);
        let Some(hunk) = file.hunks.last_mut() else { return };
        if hunk.header.is_empty() && hunk.old_start == 0 {
            // A headerless hunk has no numbers.
            (old_line, new_line) = (0, 0);
        }
        hunk.lines.push(DiffLine { kind, text: raw.get(1..).unwrap_or("").to_string(), old_line, new_line });
    }

    fn ensure_hunk(&mut self) {
        if self.files.is_empty() {
            self.start_file();
        }
        if !self.hunk_open {
            if let Some(file) = self.files.last_mut() {
                file.hunks.push(DiffHunk::default());
            }
            (self.hunk_open, self.old_left, self.new_left, self.loose) = (true, 0, 0, true);
        }
    }

    fn open_hunk(&mut self, raw: &str, hunk: &Hunk) {
        if self.files.is_empty() {
            self.start_file();
        }
        (self.old_left, self.new_left, self.loose) = (hunk.old_count, hunk.new_count, false);
        (self.old_line, self.new_line) = (hunk.old_start, hunk.new_start);
        if let Some(file) = self.files.last_mut() {
            let (old_start, new_start) = (hunk.old_start, hunk.new_start);
            file.hunks.push(DiffHunk { header: raw.to_string(), old_start, new_start, lines: Vec::new() });
            self.hunk_open = true;
        }
    }

    /// The file headers: they name the file and carry no line. A `---` line is a header only when a
    /// `+++` line follows it, so a removed line that starts with `--` is not.
    fn header(&mut self, raw: &str, next: &str) -> bool {
        const SILENT: [&str; 7] =
            ["index ", "new file mode", "deleted file mode", "similarity index", "rename to ", "old mode", "new mode"];
        if raw.starts_with("diff --git ") {
            self.pending_old.clear();
            self.rename_from.clear();
            self.start_file();
        } else if let Some(field) = raw.strip_prefix("--- ").filter(|_| next.starts_with("+++ ")) {
            (self.pending_old, self.expect_plus) = (diff_path(field), true);
            if self.file_has_hunks() {
                self.start_file();
            }
        } else if let Some(field) = raw.strip_prefix("+++ ").filter(|_| self.expect_plus) {
            self.expect_plus = false;
            self.name_path(diff_path(field));
        } else if let Some(from) = raw.strip_prefix("rename from ") {
            self.rename_from = from.to_string();
        } else {
            return SILENT.iter().any(|prefix| raw.starts_with(prefix));
        }
        true
    }

    /// Sets the path the `+++` line names.
    fn name_path(&mut self, path: String) {
        if self.files.is_empty() || self.file_has_hunks() {
            self.start_file();
        }
        let pending = std::mem::take(&mut self.pending_old);
        let renamed = std::mem::take(&mut self.rename_from);
        let Some(file) = self.files.last_mut() else { return };
        if !renamed.is_empty() {
            file.old_path = renamed;
        } else if !pending.is_empty() && !path.is_empty() && pending != path {
            file.old_path.clone_from(&pending);
        }
        file.path = if path.is_empty() { pending } else { path };
    }
}

/// The path of a `---`/`+++` line, without its timestamp and `a/` or `b/`; `/dev/null` is no path.
fn diff_path(field: &str) -> String {
    let path = field.split('\t').next().unwrap_or("").trim();
    if path == "/dev/null" {
        return String::new();
    }
    path.strip_prefix("a/").or_else(|| path.strip_prefix("b/")).unwrap_or(path).to_string()
}
