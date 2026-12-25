//! The bounds of a detail: a tool result must never cost much more than its own size. JSON is checked
//! for depth before it is indented, indenting and copies run under a byte budget, the whole response
//! has a backstop, and the display strings pass the redactor once more.

use std::time::{Duration, SystemTime};

use super::table::MAX_TABLE_ROWS;
use super::{ansi::strip_ansi, Detail};
use crate::view::Redactor;

/// The most columns of a table.
pub const MAX_TABLE_COLUMNS: usize = 200;
/// The most cells of a table.
pub const MAX_TABLE_CELLS: usize = MAX_TABLE_COLUMNS * MAX_TABLE_ROWS;
/// The most bytes of each copy text of a table.
pub const MAX_COPY_BYTES: usize = 1 << 20;
/// The most bytes of the indented text of a JSON value.
pub const MAX_INDENT_BYTES: usize = 1 << 20;
/// How deep a JSON value may nest to be read as structure; a deeper one reads as text.
pub const MAX_NESTING: usize = 64;
/// The backstop of one detail.
pub const MAX_RESPONSE_BYTES: usize = 8 << 20;
/// The most lines of a diff read as structure.
pub const MAX_DIFF_LINES: usize = 100_000;
/// The most characters of the danger line of a failed item.
pub const MAX_REASON_CHARS: usize = 512;

/// The first non-empty line of the output without escape sequences.
pub(super) fn reason_line(text: &str) -> String {
    let plain = strip_ansi(text).text;
    let Some(line) = plain.split('\n').map(str::trim).find(|line| !line.is_empty()) else { return String::new() };
    match line.char_indices().nth(MAX_REASON_CHARS) {
        None => line.to_string(),
        Some((end, _)) => format!("{}\u{2026}", line.get(..end).unwrap_or("")),
    }
}

/// How long ago a result arrived, at `now`; empty when a time is unknown.
pub(super) fn read_label(updated: Option<SystemTime>, now: Option<SystemTime>) -> String {
    let Some((updated, now)) = updated.zip(now) else { return String::new() };
    let age = now.duration_since(updated).unwrap_or(Duration::ZERO).as_secs();
    match age {
        0..60 => "Read just now".to_string(),
        60..3600 => format!("Read {} min ago", age / 60),
        3600..86_400 => format!("Read {} h ago", age / 3600),
        _ => format!("Read {} d ago", age / 86_400),
    }
}

/// Wire overhead of one message of each repeated kind, above its text. The fixed part covers the
/// labels, the cut, the input block and every fixed field.
const OVERHEAD_LINE: usize = 40;
const OVERHEAD_HUNK: usize = 80;
const OVERHEAD_FILE: usize = 80;
const OVERHEAD_CELL: usize = 24;
const OVERHEAD_ROW: usize = 8;
const OVERHEAD_ENTRY: usize = 32;
const OVERHEAD_SPAN: usize = 48;
const OVERHEAD_FIXED: usize = 1024;

impl Detail {
    /// An upper bound of the encoded response: the bytes of text plus the wire overhead of each
    /// line, hunk, file, cell, row, entry and span.
    pub fn size(&self) -> usize {
        let mut size = OVERHEAD_FIXED + self.title.len() + self.reason.len() + self.locked_note.len();
        let mut add = |text: &str| size = size.saturating_add(text.len() + 8);
        for block in [&self.input, &self.report, &self.json, &self.text].into_iter().flatten() {
            add(&block.text);
        }
        let mut overhead = 0usize;
        if let Some(body) = &self.terminal {
            add(&body.command);
            add(&body.output);
            overhead += OVERHEAD_SPAN * body.spans.len();
        }
        for file in self.diff.iter().flat_map(|body| &body.files) {
            add(&file.path);
            add(&file.old_path);
            overhead += OVERHEAD_FILE;
            for hunk in &file.hunks {
                add(&hunk.header);
                hunk.lines.iter().for_each(|line| add(&line.text));
                overhead += OVERHEAD_HUNK + OVERHEAD_LINE * hunk.lines.len();
            }
        }
        if let Some(body) = &self.entries {
            body.entries.iter().for_each(|entry| add(&entry.path));
            overhead += OVERHEAD_ENTRY * body.entries.len();
        }
        if let Some(body) = &self.fetched {
            add(&body.url);
            add(&body.output);
        }
        if let Some(body) = &self.table {
            let table = &body.table;
            table.columns.iter().for_each(|column| add(column));
            table.rows.iter().flatten().for_each(|cell| add(&cell.text));
            [&body.csv, &body.json, &body.raw].into_iter().for_each(|text| add(text));
            overhead += OVERHEAD_ROW * table.rows.len() + OVERHEAD_CELL * table.columns.len();
            overhead += OVERHEAD_CELL * table.rows.iter().map(Vec::len).sum::<usize>();
        }
        if let Some(body) = &self.jira {
            [&body.card.key, &body.card.title, &body.card.status_name].into_iter().for_each(|text| add(text));
        }
        if let Some(body) = &self.mcp_error {
            let error = &body.error;
            [&error.code, &error.message, &error.details, &body.raw].into_iter().for_each(|text| add(text));
        }
        size.saturating_add(overhead)
    }
}

/// Replaces `text` when the redactor changes it, and says whether it did.
fn mask(text: &mut String, redactor: &dyn Redactor) -> bool {
    let masked = redactor.redact(text);
    if masked == text.as_str() {
        return false;
    }
    *text = masked.into_owned();
    true
}

/// The backstop after the cut. Texts that are raw pieces of already redacted text are not run again;
/// the decoded or normalised fields were redacted before any cut and run once more here.
pub(super) fn redact_detail(detail: &mut Detail, redactor: &dyn Redactor) {
    mask(&mut detail.title, redactor);
    mask(&mut detail.reason, redactor);
    if let Some(body) = &mut detail.terminal {
        mask(&mut body.command, redactor);
        // The spans' offsets no longer fit a changed output.
        if mask(&mut body.output, redactor) {
            body.spans.clear();
        }
    }
    for column in detail.table.iter_mut().flat_map(|body| &mut body.table.columns) {
        mask(column, redactor);
    }
    if let Some(body) = &mut detail.jira {
        for text in [&mut body.card.key, &mut body.card.title, &mut body.card.status_name] {
            mask(text, redactor);
        }
    }
    if let Some(body) = &mut detail.mcp_error {
        for text in [&mut body.error.code, &mut body.error.message, &mut body.error.details] {
            mask(text, redactor);
        }
    }
}
