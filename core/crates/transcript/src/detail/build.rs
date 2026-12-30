//! Projects one item into its detail: which body reads it, the previews and cuts, the backstop and
//! the final redaction.

use std::borrow::Cow;

use super::error::format_count;
use super::guard::{reason_line, redact_detail, MAX_RESPONSE_BYTES};
use super::{strip_ansi, Detail, DetailCut, DetailLabels, DetailSource, DetailText, TerminalBody};
use super::{FULL_BYTES, PREVIEW_BYTES, PREVIEW_LINES};
use crate::item::Kind;
use crate::row::own_tool;
use crate::row::{first, inspect_row, RowItem, RowSpec};
use crate::text::{prefix, valid_utf8};

pub(super) const LABEL_INPUT: &str = "input";
pub(super) const LABEL_OUTPUT: &str = "output";

pub(super) struct Builder<'a> {
    pub src: &'a DetailSource<'a>,
    pub item: RowItem,
    pub spec: RowSpec,
    /// The sanitised full text. Structured readers parse its first [`FULL_BYTES`], so a preview
    /// still reads a table or a JSON whose end lies past the preview.
    pub text: Cow<'a, str>,
    pub input: String,
    pub omitted: u64,
    pub too_big: bool,
    pub d: Detail,
}

/// The first part of `text` within `max_bytes` and, when `max_lines` is above zero, that many lines,
/// and the bytes left out. A cut never splits a character.
pub(super) fn cut_text(text: &str, max_bytes: usize, max_lines: usize) -> (&str, usize) {
    let mut head = prefix(text, max_bytes);
    if max_lines > 0 {
        if let Some((at, _)) = head.match_indices('\n').nth(max_lines - 1) {
            head = head.get(..=at).unwrap_or(head);
        }
    }
    (head, text.len() - head.len())
}

pub(super) fn bytes(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// Projects one item into its detail; `None` when the item does not open, by the same rules as
/// [`RowSpec::opens`], because the row is computed here from the same item.
pub fn build_detail(src: &DetailSource<'_>) -> Option<Detail> {
    let text = valid_utf8(src.text);
    // The input is cut before anything reads it, so a huge one costs no more than the cap.
    let whole_input = valid_utf8(src.input);
    let (input, cut_input) = cut_text(&whole_input, FULL_BYTES, 0);
    let mut item = src.item.clone();
    item.view.text = text.to_string();
    let mut spec = inspect_row(&item);
    spec.fill_detail(&item, src.vendor);
    if !spec.opens {
        return None;
    }
    let mut b =
        Builder { src, item, spec, input: input.to_string(), text, omitted: bytes(cut_input), too_big: false, d: Detail::default() };
    b.d.labels = DetailLabels { copy: "Copy", copied: "Copied", wrap: "Wrap lines" };
    if b.item.meta.status == "failed" {
        b.d.reason = reason_line(&b.text);
    }
    b.build();
    let budget = if src.budget > 0 { src.budget } else { MAX_RESPONSE_BYTES };
    if b.d.size() > budget {
        b.degrade();
    }
    if let Some(redactor) = src.redactor {
        redact_detail(&mut b.d, redactor);
    }
    b.note_cut();
    Some(b.d).filter(Detail::has_body)
}

impl Builder<'_> {
    /// The work text of the structured readers.
    pub(super) fn work(&self) -> &str {
        prefix(&self.text, FULL_BYTES)
    }

    fn note_cut(&mut self) {
        if self.omitted == 0 && !self.too_big {
            return;
        }
        let mut note = String::new();
        if self.omitted > 0 {
            let shown = usize::try_from(self.omitted.min(1 << 31)).unwrap_or(0);
            note = format!("Showing the first part ({} bytes cut).", format_count(shown));
        }
        if self.too_big {
            note = format!("This result is too large to show as a structured view. {note}").trim().to_string();
        }
        let show_full_label = if !self.src.full && self.omitted > 0 { "Show full output" } else { "" };
        self.d.cut = Some(DetailCut { omitted_bytes: self.omitted, note, show_full_label });
    }

    /// The backstop: a response over the budget becomes a cut text body, with the structured body
    /// gone.
    fn degrade(&mut self) {
        let d = std::mem::take(&mut self.d);
        let (shown, omitted) = cut_text(&self.text, PREVIEW_BYTES, PREVIEW_LINES);
        (self.omitted, self.too_big) = (bytes(omitted), true);
        let text = Some(DetailText { label: LABEL_OUTPUT, text: shown.to_string() });
        self.d = Detail { title: d.title, reason: d.reason, labels: d.labels, text, ..Detail::default() };
    }

    pub(super) fn byte_cap(&self) -> usize {
        if self.src.full {
            FULL_BYTES
        } else {
            PREVIEW_BYTES
        }
    }

    pub(super) fn line_cap(&self) -> usize {
        if self.src.full {
            0
        } else {
            PREVIEW_LINES
        }
    }

    /// Cuts a text to the cap of this request and counts what it left out.
    pub(super) fn preview(&mut self, text: &str) -> String {
        let (shown, omitted) = cut_text(text, self.byte_cap(), self.line_cap());
        self.omitted = self.omitted.saturating_add(bytes(omitted));
        shown.to_string()
    }

    /// Masks a text the host decoded, before any cut can split a value.
    pub(super) fn redact(&self, text: &str) -> String {
        match self.src.redactor {
            Some(redactor) if !text.is_empty() => redactor.redact(text).into_owned(),
            _ => text.to_string(),
        }
    }

    pub(super) fn set_text(&mut self, text: &str) {
        let text = self.preview(text);
        self.d.text = Some(DetailText { label: LABEL_OUTPUT, text });
    }

    pub(super) fn set_full_text(&mut self) {
        let text = std::mem::take(&mut self.text);
        self.set_text(&text);
        self.text = text;
    }

    pub(super) fn set_terminal(&mut self, command: &str, output: &str) {
        let shown = self.preview(output);
        let stripped = strip_ansi(&shown);
        let masked = self.redact(command);
        let body = TerminalBody {
            command: self.preview(&masked),
            output: stripped.text,
            command_prefix: if command.is_empty() { "" } else { "$ " },
            spans: stripped.spans,
        };
        self.d.terminal = Some(body);
        self.d.title = first(&[&self.d.title, "shell"]);
    }

    fn build(&mut self) {
        match self.item.kind {
            Kind::Notice => self.notice(),
            Kind::ToolCall | Kind::FileChange | Kind::Subagent | Kind::Command => self.tool(),
            // Every other item is its text: a thought, a message, a decided approval, a proposal.
            _ => {
                if let Some(reasoning) = &self.spec.detail.reasoning {
                    self.d.title.clone_from(&reasoning.label);
                }
                self.set_full_text();
            }
        }
    }

    fn notice(&mut self) {
        let text = std::mem::take(&mut self.text);
        if let Some(hook) = &self.spec.detail.hook {
            self.d.title.clone_from(&hook.title);
            self.set_terminal("", &text);
        } else if let Some(exit) = &self.spec.detail.vendor_exit {
            self.d.title.clone_from(&exit.title);
            let output = first(&[&exit.tail, &text]);
            self.set_terminal("", &output);
        } else if let Some(compacted) = &self.spec.detail.compacted {
            self.d.title.clone_from(&compacted.title);
            let body = first(&[&compacted.body, &text]);
            self.set_text(&body);
        } else {
            self.set_text(&text);
        }
        self.text = text;
    }

    fn tool(&mut self) {
        // The row of a tool of Fugue says words, so the opened row names it, over its arguments.
        if let Some(own) = own_tool(&self.item) {
            self.named_input(own.name);
            // Without a result yet the arguments are the body: an empty output card says nothing.
            if self.text.is_empty() {
                self.d.text = self.d.input.take();
            } else {
                self.set_full_text();
            }
            return;
        }
        if self.by_verb() {
            return;
        }
        // A body that could not read its shape falls back to the output text, then to the input.
        if self.text.is_empty() {
            self.input_only();
        } else {
            self.set_full_text();
        }
    }
}
