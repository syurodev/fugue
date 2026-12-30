//! The body of a tool with no verb of its own: the first reader of its result that takes it, of the
//! Jira card, the MCP error, the data table, the JSON tree and plain text.

use super::build::{Builder, LABEL_INPUT, LABEL_OUTPUT};
use super::entries::input_text;
use super::error::format_count;
use super::guard::read_label;
use super::table::{parse_tabular, pretty_json, MAX_TABLE_ROWS};
use super::{jira_card_of, parse_mcp_error, DetailText, JiraBody, McpErrorBody, Table, TableBody};
use crate::row::first;

/// `server.tool` for an MCP tool, the tool's name otherwise and `fallback` for no name.
fn tool_title(tool: &str, fallback: &str) -> String {
    let parts = tool.strip_prefix("mcp__").and_then(|rest| rest.split_once("__"));
    match parts {
        Some((server, name)) if !server.is_empty() && !name.is_empty() => format!("{server}.{name}"),
        _ => first(&[tool, fallback]),
    }
}

/// `2 rows`, or `100 of 250 rows` when the table is cut.
fn rows_label(table: &Table) -> String {
    if table.truncated {
        return format!("{} of {} rows", format_count(table.rows.len()), format_count(table.total_rows));
    }
    if table.total_rows == 1 {
        return "1 row".to_string();
    }
    format!("{} rows", format_count(table.total_rows))
}

/// Which copies were too large to build; empty when both were built.
fn copy_note(csv: bool, json: bool) -> &'static str {
    match (csv, json) {
        (false, false) => "The CSV and JSON copies are too large.",
        (false, true) => "The CSV copy is too large.",
        (true, false) => "The JSON copy is too large.",
        (true, true) => "",
    }
}

impl Builder<'_> {
    /// Runs when the tool wrote anything or failed.
    pub(super) fn registry(&mut self) -> bool {
        if self.text.is_empty() && self.item.meta.status != "failed" {
            return false;
        }
        let tool = self.item.meta.tool.clone();
        self.add_input();
        if let Some(mut card) = jira_card_of(&tool, &self.item.meta.status, &self.input, self.work()) {
            (card.key, card.title, card.status_name) = (self.redact(&card.key), self.redact(&card.title), self.redact(&card.status_name));
            let read_label = read_label(self.item.updated_at, self.src.now);
            self.d.jira = Some(JiraBody { card, read_label });
        } else if !(self.mcp_error(&tool) || self.table(&tool) || self.json_tree(&tool)) {
            self.set_full_text();
        }
        true
    }

    /// Shows the tool's input above its result.
    fn add_input(&mut self) {
        self.named_input(LABEL_INPUT);
    }

    /// The input block above the result, under `label`.
    pub(super) fn named_input(&mut self, label: &'static str) {
        if self.input.is_empty() {
            return;
        }
        let input = std::mem::take(&mut self.input);
        let (text, _) = input_text(&input);
        let shown = self.preview(&text);
        drop(text);
        self.input = input;
        self.d.input = Some(DetailText { label, text: shown });
    }

    fn mcp_error(&mut self, tool: &str) -> bool {
        let Some(mut error) = parse_mcp_error(tool, &self.item.meta.status, self.work()) else { return false };
        error.code = self.redact(&error.code);
        let (message, details) = (self.redact(&error.message), self.redact(&error.details));
        (error.message, error.details) = (self.preview(&message), self.preview(&details));
        let raw = first(&[self.work(), &error.message]);
        self.d.title = tool_title(tool, "Error");
        self.d.mcp_error = Some(McpErrorBody {
            raw: self.preview(&raw),
            error,
            error_label: "Error",
            show_details: "Show structured details",
            hide_details: "Hide structured details",
            details_label: "Details",
            raw_label: "Raw",
        });
        true
    }

    fn table(&mut self, tool: &str) -> bool {
        let Some(mut table) = parse_tabular(self.work(), MAX_TABLE_ROWS) else { return false };
        if let Some(redactor) = self.src.redactor {
            table.redact(|text| {
                let masked = redactor.redact(text);
                (!text.is_empty() && masked != text).then(|| masked.into_owned())
            });
        }
        let note = if table.truncated {
            format!("Showing first {} of {} rows.", format_count(table.rows.len()), format_count(table.total_rows))
        } else {
            String::new()
        };
        let columns_note = if table.total_columns > table.columns.len() {
            format!("Showing the first {} of {} columns.", format_count(table.columns.len()), format_count(table.total_columns))
        } else {
            String::new()
        };
        let text = std::mem::take(&mut self.text);
        let raw = self.preview(crate::text::prefix(&text, super::FULL_BYTES));
        self.text = text;
        let (csv, json) = table.copies();
        self.d.title = tool_title(tool, "Table");
        self.d.table = Some(TableBody {
            rows_label: rows_label(&table),
            copy_note: copy_note(csv.is_some(), json.is_some()),
            csv: csv.unwrap_or_default(),
            json: json.unwrap_or_default(),
            raw,
            note,
            columns_note,
            empty_note: "No rows returned.",
            copy_csv: "Copy CSV",
            copied_csv: "Copied CSV",
            copy_json: "Copy JSON",
            copied_json: "Copied JSON",
            table_label: "Table",
            raw_label: "Raw",
            table,
        });
        true
    }

    fn json_tree(&mut self, tool: &str) -> bool {
        let Some(pretty) = pretty_json(self.work()) else { return false };
        self.d.title = tool_title(tool, "JSON");
        let text = self.preview(&pretty);
        self.d.json = Some(DetailText { label: LABEL_OUTPUT, text });
        true
    }
}
