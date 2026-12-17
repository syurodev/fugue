//! Maps a host transcript entry onto the row kinds the list can draw. The Electron renderer decides rows
//! in `desktop/src/renderer/modules/session/transcript/rowSpec.ts`; this keeps its split (user, assistant,
//! tool and command rows, file changes as diffs) and sends everything else to the plain fallback row.

use std::sync::Arc;

use gpui::SharedString;

use super::model::{Diff, DiffLine, DiffOp, Item, Kind, Tool, ToolIcon};
use crate::hostlink::pb::transcript::TranscriptKind;
use crate::hostlink::Entry;

/// A tool's output is shown whole when expanded, in a plain block; a huge one would make that row cost
/// more than the virtual list can hide.
const MAX_OUTPUT_CHARS: usize = 6_000;
const MAX_DIFF_LINES: usize = 400;
const MAX_DETAIL_CHARS: usize = 160;

pub fn item(entry: &Entry) -> Item {
    // A sequence is unique inside a session and never reused, so it keys element state and caches.
    Item { id: entry.sequence, kind: kind(entry) }
}

fn kind(entry: &Entry) -> Kind {
    if entry.content_locked {
        return Kind::Plain("Content is locked".into());
    }
    let text = entry.view.text.trim_end();
    match entry.kind {
        TranscriptKind::UserMessage => Kind::User(text.to_owned().into()),
        TranscriptKind::AssistantMessage => Kind::Assistant(text.to_owned().into()),
        TranscriptKind::ToolCall | TranscriptKind::Command => Kind::Tool(Arc::new(tool(entry))),
        TranscriptKind::FileChange | TranscriptKind::TurnDiff => change(entry),
        TranscriptKind::Reasoning => Kind::Plain(format!("Thinking: {}", first_line(text)).into()),
        TranscriptKind::Usage => {
            Kind::Plain(format!("usage: {} in, {} out tokens", entry.metadata.input_tokens, entry.metadata.output_tokens).into())
        }
        other => Kind::Plain(plain(entry, other).into()),
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    truncate(line, MAX_DETAIL_CHARS)
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn plain(entry: &Entry, kind: TranscriptKind) -> String {
    let label = kind.as_str_name().trim_start_matches("TRANSCRIPT_KIND_").to_lowercase().replace('_', " ");
    let body = [&entry.view.title, &entry.view.text].into_iter().map(|s| first_line(s)).find(|s| !s.is_empty());
    match body {
        Some(body) => format!("{label}: {body}"),
        None => label,
    }
}

fn tool(entry: &Entry) -> Tool {
    let name = entry.metadata.tool.as_str();
    let command = entry.kind == TranscriptKind::Command;
    let label = if command {
        "Ran".to_owned()
    } else if name.is_empty() {
        "Tool".to_owned()
    } else {
        name.to_owned()
    };
    let detail = tool_detail(entry, &label);
    Tool {
        icon: if command { ToolIcon::Terminal } else { icon_of(name) },
        label: label.into(),
        detail: detail.into(),
        output: truncate(entry.view.text.trim_end(), MAX_OUTPUT_CHARS).into(),
    }
}

/// What the row says after its label: the object of the call (command, path, pattern) from the tool input,
/// else the title or input text, and nothing when that only repeats the label.
fn tool_detail(entry: &Entry, label: &str) -> String {
    const OBJECT_KEYS: [&str; 6] = ["command", "file_path", "path", "pattern", "url", "description"];
    let from_input = serde_json::from_str::<serde_json::Value>(&entry.view.input)
        .ok()
        .and_then(|input| OBJECT_KEYS.iter().find_map(|key| input.get(key)?.as_str().map(first_line)))
        .filter(|s| !s.is_empty());
    from_input
        .or_else(|| [&entry.view.title, &entry.view.input].into_iter().map(|s| first_line(s)).find(|s| !s.is_empty() && s != label))
        .unwrap_or_default()
}

fn icon_of(tool: &str) -> ToolIcon {
    let name = tool.to_lowercase();
    if name.contains("bash") || name.contains("shell") || name.contains("command") {
        ToolIcon::Terminal
    } else if name.contains("grep") || name.contains("glob") || name.contains("search") || name.contains("find") {
        ToolIcon::Search
    } else if name.contains("edit") || name.contains("write") || name.contains("patch") {
        ToolIcon::Edit
    } else {
        ToolIcon::File
    }
}

fn is_unified_diff(text: &str) -> bool {
    text.lines().any(|l| l.starts_with("@@") || l.starts_with("diff --git"))
}

fn change(entry: &Entry) -> Kind {
    let text = entry.view.text.trim_end();
    if text.is_empty() {
        let m = &entry.metadata;
        return Kind::Plain(format!("changes: +{} -{}", m.lines_added, m.lines_removed).into());
    }
    if !is_unified_diff(text) {
        return Kind::Code(fenced(text).into());
    }
    let path = entry.view.files.first().map(|f| f.header.clone()).filter(|h| !h.is_empty()).unwrap_or_else(|| entry.view.title.clone());
    let mut lines: Vec<DiffLine> = text
        .lines()
        .filter(|l| !(l.starts_with("+++") || l.starts_with("---") || l.starts_with("diff ") || l.starts_with("index ")))
        .map(|l| {
            let (op, body) = match l.chars().next() {
                Some('@') => (DiffOp::Hunk, l),
                Some('+') => (DiffOp::Add, &l[1..]),
                Some('-') => (DiffOp::Remove, &l[1..]),
                Some(' ') => (DiffOp::Context, &l[1..]),
                _ => (DiffOp::Context, l),
            };
            DiffLine { op, text: SharedString::from(body.to_owned()) }
        })
        .collect();
    let count = |op| lines.iter().filter(|l| l.op == op).count();
    let (added, removed) = (count(DiffOp::Add), count(DiffOp::Remove));
    if lines.len() > MAX_DIFF_LINES {
        let more = lines.len() - MAX_DIFF_LINES;
        lines.truncate(MAX_DIFF_LINES);
        lines.push(DiffLine { op: DiffOp::Context, text: format!("… {more} more lines").into() });
    }
    Kind::Diff(Arc::new(Diff { path: path.into(), added, removed, lines }))
}

/// Markdown for a block of code; the fence is longer than any run of backticks inside, so the text
/// cannot close it early.
fn fenced(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{}\n{fence}", truncate(text, MAX_OUTPUT_CHARS))
}
