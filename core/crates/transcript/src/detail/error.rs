//! The error card of a failed tool result: an MCP error envelope, or a result whose status says it
//! failed.

use super::guard::MAX_INDENT_BYTES;
use super::MAX_NESTING;
use crate::json::{compact, depth_within, indent, Type, Value};
use crate::row::first_non_empty;
use crate::text::{lower, opaque_debug};

const TOOL_FAILED: &str = "Tool execution failed";

/// The error a failed tool result carries.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct McpError {
    /// The vendor's code, if any.
    pub code: String,
    /// What went wrong.
    pub message: String,
    /// The structured details as text; empty when there are none.
    pub details: String,
}

opaque_debug!(McpError);

fn is_failed_status(status: &str) -> bool {
    matches!(status, "failed" | "error" | "errored" | "denied" | "cancelled" | "canceled" | "timeout")
}

/// The JSON object the text is.
fn plain_object(text: &str) -> Option<Value<'_>> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || !depth_within(trimmed, MAX_NESTING) {
        return None;
    }
    Value::first(trimmed).filter(|value| value.kind() == Type::Object)
}

fn as_string(value: Option<Value<'_>>) -> String {
    value.and_then(Value::string).map(|text| text.into_owned()).unwrap_or_default()
}

fn optional_code(value: Option<Value<'_>>) -> String {
    match value {
        Some(value) if value.kind() == Type::Number => value.raw().to_string(),
        value => as_string(value),
    }
}

/// The first value that is present and not null.
fn first_value<'a>(values: &[Option<Value<'a>>]) -> Option<Value<'a>> {
    values.iter().flatten().copied().find(|value| !value.is_null())
}

/// The text blocks of an MCP `content` array.
fn content_text(value: Option<Value<'_>>) -> String {
    let parts: Vec<String> = value
        .into_iter()
        .flat_map(Value::elements)
        .map(|block| as_string(block.get("text")).trim().to_string())
        .filter(|text| !text.is_empty())
        .collect();
    parts.join("\n")
}

/// A string as itself, anything else as indented JSON.
fn details_text(value: Option<Value<'_>>) -> String {
    let Some(value) = value else { return String::new() };
    if let Some(text) = value.string() {
        return text.into_owned();
    }
    let compacted = compact(value);
    indent(&compacted, MAX_INDENT_BYTES).unwrap_or(compacted)
}

/// Reads a failed tool result or an MCP error envelope: a JSON object with `error` or `isError`, or
/// any result whose status says it failed.
pub fn parse_mcp_error(tool: &str, status: &str, text: &str) -> Option<McpError> {
    let object = plain_object(text);
    if let Some(found) = object.and_then(|object| error_from_object(object, text)) {
        return Some(found);
    }
    let normalized = lower(status.trim());
    if !is_failed_status(&normalized) {
        return None;
    }
    let field = |key: &str| object.and_then(|object| object.get(key));
    let fallback = format!("Tool {tool} {normalized}");
    Some(McpError {
        code: optional_code(field("code")),
        message: first_non_empty(&[as_string(field("message")).trim(), text.trim(), &fallback]),
        details: details_text(first_value(&[field("details"), field("data")])),
    })
}

fn error_from_object(object: Value<'_>, text: &str) -> Option<McpError> {
    let code = || optional_code(object.get("code"));
    let details = || details_text(first_value(&[object.get("details"), object.get("data")]));
    let message = as_string(object.get("message"));
    let failure = object.get("error").filter(|failure| !failure.is_null() && failure.raw() != "false");
    if let Some(failure) = failure {
        return Some(match failure.kind() {
            Type::String => {
                McpError { code: code(), message: first_non_empty(&[as_string(Some(failure)).trim(), TOOL_FAILED]), details: details() }
            }
            Type::Object => {
                let inner = as_string(failure.get("message"));
                let mut inner = inner.trim().to_string();
                if inner.is_empty() {
                    inner = compact(failure);
                }
                McpError {
                    code: first_non_empty(&[&optional_code(failure.get("code")), &code()]),
                    message: inner,
                    details: details_text(first_value(&[
                        failure.get("details"),
                        failure.get("data"),
                        object.get("details"),
                        object.get("data"),
                    ])),
                }
            }
            _ => McpError {
                code: code(),
                message: first_non_empty(&[message.trim(), &content_text(object.get("content")), TOOL_FAILED]),
                details: details(),
            },
        });
    }
    object.get("isError").filter(|flag| flag.raw() == "true").map(|_| McpError {
        code: code(),
        message: first_non_empty(&[message.trim(), &content_text(object.get("content")), text.trim(), TOOL_FAILED]),
        details: details(),
    })
}

/// A count with a comma every three digits.
pub(crate) fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}
