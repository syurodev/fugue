//! The card of a finished Jira issue read: which tool names read Jira and the fields of the output.
//! Output that is not the shape is not a card. Every field is the vendor's data.

use std::sync::LazyLock;

use regex::Regex;

use crate::json::{Type, Value};
use crate::text::{opaque_debug, upper};

/// How deep the issue is looked for inside an MCP content envelope.
const MAX_DEPTH: usize = 3;

/// The compact card of a Jira issue read.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default, PartialEq)]
pub struct JiraCard {
    /// The issue key.
    pub key: String,
    /// The summary.
    pub title: String,
    /// The status as Jira names it.
    pub status_name: String,
    /// `todo`, `in_progress` or `done`.
    pub status_category: &'static str,
}

opaque_debug!(JiraCard);

static READ_TOOL: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?is)^mcp__.*atlassian.*__getJiraIssue$").ok());
static ISSUE_KEY: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$").ok());

fn is_key(text: &str) -> bool {
    ISSUE_KEY.as_ref().is_some_and(|key| key.is_match(text))
}

fn decode_any(text: &str) -> Option<Value<'_>> {
    Value::decoded(text.trim())
}

fn trimmed(value: Option<Value<'_>>) -> String {
    value.and_then(Value::string).map(|text| text.trim().to_string()).unwrap_or_default()
}

fn object(value: Option<Value<'_>>) -> Option<Value<'_>> {
    value.filter(|value| value.kind() == Type::Object)
}

fn card_of(issue: Value<'_>, fields: Value<'_>) -> Option<JiraCard> {
    let status = object(fields.get("status"));
    let category = object(status.and_then(|status| status.get("statusCategory")));
    let card = JiraCard {
        key: trimmed(issue.get("key")),
        title: trimmed(fields.get("summary")),
        status_name: trimmed(status.and_then(|status| status.get("name"))),
        status_category: match trimmed(category.and_then(|category| category.get("key"))).as_str() {
            "new" => "todo",
            "indeterminate" => "in_progress",
            "done" => "done",
            _ => "",
        },
    };
    let whole = is_key(&card.key) && !card.title.is_empty() && !card.status_name.is_empty() && !card.status_category.is_empty();
    whole.then_some(card)
}

/// What the search found: the first issue, with its card when its fields are complete.
struct Found(Option<JiraCard>);

/// The issue inside plain JSON, or inside an MCP text block that holds one JSON value.
fn find_issue(value: Value<'_>, depth: usize) -> Option<Found> {
    if depth > MAX_DEPTH {
        return None;
    }
    match value.kind() {
        Type::Array => value.elements().find_map(|entry| find_issue(entry, depth + 1)),
        Type::Object => {
            if let Some(fields) = object(value.get("fields")) {
                return Some(Found(card_of(value, fields)));
            }
            let text_block = value.get("type").and_then(Value::string).is_some_and(|kind| kind == "text");
            if let Some(text) = value.get("text").and_then(Value::string).filter(|_| text_block) {
                return find_issue(decode_any(&text)?, depth + 1);
            }
            find_issue(value.get("content")?, depth + 1)
        }
        _ => None,
    }
}

/// Reads the card fields; `None` when the output lacks the key, the title, the status or its category.
pub fn parse_jira_issue(output: &str) -> Option<JiraCard> {
    find_issue(decode_any(output)?, 0)?.0
}

/// The card of a finished Jira read; `None` for any other call. An output whose key differs from the
/// one the input asked for is somebody else's issue: no card.
pub fn jira_card_of(tool: &str, status: &str, input: &str, output: &str) -> Option<JiraCard> {
    if status == "failed" || !READ_TOOL.as_ref().is_some_and(|tools| tools.is_match(tool)) {
        return None;
    }
    let card = parse_jira_issue(output)?;
    let requested = upper(&trimmed(decode_any(input).and_then(|input| object(Some(input))).and_then(|input| input.get("issueIdOrKey"))));
    if !requested.is_empty() && is_key(&requested) && requested != card.key {
        return None;
    }
    Some(card)
}
