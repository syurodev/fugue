//! The bodies of a tool with a verb of its own: the diff, the terminal, the entries, the report, the
//! fetched page, and the input when there is nothing else.

use std::sync::LazyLock;

use regex::Regex;

use super::build::{bytes, cut_text, Builder, LABEL_INPUT, LABEL_OUTPUT};
use super::error::format_count;
use super::guard::MAX_DIFF_LINES;
use super::table::pretty_json;
use super::{parse_unified_diff, DetailEntry, DetailText, DiffBody, EntriesBody, FetchedBody, MAX_ENTRIES};
use crate::item::Kind;
use crate::row::{first, parse_tool_input, VERB_CREATED, VERB_EDITED, VERB_FETCHED, VERB_LISTED, VERB_RAN, VERB_SEARCHED, VERB_SUBAGENT};

const LABEL_RESULT: &str = "result";

static ENTRY_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^(.+?):([0-9]+)(?::|$)").ok());

fn entry_of(entry: &str, with_lines: bool) -> DetailEntry {
    let found = || {
        let captures = ENTRY_LINE.as_ref().filter(|_| with_lines && entry.contains(':'))?.captures(entry)?;
        let line = captures.get(2)?.as_str().parse().ok()?;
        Some(DetailEntry { path: captures.get(1)?.as_str().to_string(), line })
    };
    found().unwrap_or_else(|| DetailEntry { path: entry.to_string(), line: 0 })
}

/// The input as indented JSON when it is JSON.
pub(super) fn input_text(input: &str) -> (std::borrow::Cow<'_, str>, bool) {
    match pretty_json(input) {
        Some(pretty) => (pretty.into(), true),
        None => (input.into(), false),
    }
}

impl Builder<'_> {
    /// The body of a tool with a verb of its own; `false` when the verb has nothing to show.
    pub(super) fn by_verb(&mut self) -> bool {
        match self.spec.verb {
            VERB_EDITED | VERB_CREATED => self.diff(),
            VERB_RAN => self.terminal(),
            VERB_SEARCHED | VERB_LISTED => self.entries(),
            VERB_SUBAGENT => self.report(),
            VERB_FETCHED => self.fetched(),
            _ => self.registry(),
        }
    }

    fn report(&mut self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        let text = std::mem::take(&mut self.text);
        let shown = self.preview(&text);
        self.text = text;
        self.d.report = Some(DetailText { label: LABEL_RESULT, text: shown });
        self.d.title = LABEL_RESULT.to_string();
        true
    }

    fn fetched(&mut self) -> bool {
        if self.spec.url.is_empty() && self.text.is_empty() {
            return false;
        }
        let text = std::mem::take(&mut self.text);
        let output = self.preview(&text);
        self.text = text;
        self.d.fetched = Some(FetchedBody { url: self.redact(&self.spec.url), output });
        true
    }

    fn diff(&mut self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        let fallback = self.redact(&first(&[&self.spec.path, &self.item.view.title]));
        let (shown, omitted) = cut_text(self.work(), self.byte_cap(), self.line_cap());
        // A diff of this many lines is read as text, and costs no more than its text.
        if shown.bytes().filter(|&b| b == b'\n').count() > MAX_DIFF_LINES {
            self.too_big = true;
            return false;
        }
        let mut files = parse_unified_diff(shown, &fallback);
        if files.is_empty() {
            return false;
        }
        self.omitted = self.omitted.saturating_add(bytes(omitted));
        // The metadata counted the whole edit; the shown text may be a cut of it.
        let (added, removed) = (self.item.meta.lines_added, self.item.meta.lines_removed);
        if !self.src.full && self.omitted == 0 && added.wrapping_add(removed) > 0 {
            if let [only] = files.as_mut_slice() {
                (only.added, only.removed) = (added, removed);
            }
        }
        self.d.title = files.first().map_or_else(String::new, |file| file.path.clone());
        self.d.diff = Some(DiffBody { files });
        true
    }

    fn terminal(&mut self) -> bool {
        let mut command = self.spec.command.clone();
        let parsed = parse_tool_input(&self.input).command;
        if !parsed.is_empty() && !command.is_empty() {
            command = parsed;
        }
        if command.is_empty() && self.text.is_empty() {
            return false;
        }
        let text = std::mem::take(&mut self.text);
        self.set_terminal(&command, &text);
        self.text = text;
        true
    }

    fn entries(&mut self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        let with_lines = self.spec.verb == VERB_SEARCHED;
        let mut found = Vec::new();
        let mut total = 0usize;
        for entry in self.work().split('\n').map(str::trim).filter(|entry| !entry.is_empty()) {
            total += 1;
            if found.len() < MAX_ENTRIES {
                found.push(entry_of(entry, with_lines));
            }
        }
        if total == 0 {
            return false;
        }
        let note =
            if total > found.len() { format!("Showing the first {} of {}.", found.len(), format_count(total)) } else { String::new() };
        self.d.entries = Some(EntriesBody { entries: found, total, note });
        true
    }

    /// The body of an item that has nothing else to show: its input, as JSON when it is JSON. A
    /// renamed file says where it came from.
    pub(super) fn input_only(&mut self) {
        self.d.input = None;
        if !self.input.is_empty() {
            let input = std::mem::take(&mut self.input);
            let (text, is_json) = input_text(&input);
            let body = DetailText { label: LABEL_INPUT, text: self.preview(&text) };
            drop(text);
            self.input = input;
            *(if is_json { &mut self.d.json } else { &mut self.d.text }) = Some(body);
        } else if self.item.kind == Kind::FileChange && !self.item.view.input.is_empty() {
            let text = format!("Renamed from {}", self.item.view.input);
            self.d.text = Some(DetailText { label: LABEL_OUTPUT, text });
        } else if !self.spec.command.is_empty() {
            let command = self.spec.command.clone();
            self.set_terminal(&command, "");
        } else if !self.item.view.input.is_empty() {
            let input = std::mem::take(&mut self.item.view.input);
            let text = self.preview(&input);
            self.item.view.input = input;
            self.d.text = Some(DetailText { label: LABEL_INPUT, text });
        } else {
            self.set_full_text();
        }
    }
}
