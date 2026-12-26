//! The reading of what a tracker's MCP tool returned in a session. The text is untrusted: its
//! size, its depth (the parser stops at 128 levels) and every value kept from it are bounded.

use std::collections::BTreeMap;
use std::time::SystemTime;

use serde_json::{Map, Value};

use crate::keys::is_jira_key;
use crate::records::Snapshot;
use crate::types::{SnapshotSource, StatusCategory};

/// The most bytes of a tool output that is read.
pub const MAX_SNAPSHOT_INPUT_BYTES: usize = 1 << 20;
const MAX_SNAPSHOT_TITLE_BYTES: usize = 4096;
const MAX_STATUS_NAME_BYTES: usize = 256;
const MAX_ASSIGNEE_BYTES: usize = 1024;
const MAX_FIELDS: usize = 32;
const MAX_FIELD_NAME_BYTES: usize = 256;
const MAX_FIELD_VALUE_BYTES: usize = 4096;

/// Whether every text of a snapshot is within what this store writes.
pub(crate) fn within_bounds(snapshot: &Snapshot) -> bool {
    snapshot.title.len() <= MAX_SNAPSHOT_TITLE_BYTES
        && snapshot.status_name.len() <= MAX_STATUS_NAME_BYTES
        && snapshot.assignee.len() <= MAX_ASSIGNEE_BYTES
        && snapshot.fields.len() <= MAX_FIELDS
        && snapshot.fields.iter().all(|(name, value)| name.len() <= MAX_FIELD_NAME_BYTES && value.len() <= MAX_FIELD_VALUE_BYTES)
}

/// A missing or `null` value is the empty one; another type fails.
fn object(value: Option<&Value>) -> Option<Option<&Map<String, Value>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Object(map)) => Some(Some(map)),
        Some(_) => None,
    }
}

fn text(value: Option<&Value>) -> Option<&str> {
    match value {
        None | Some(Value::Null) => Some(""),
        Some(Value::String(text)) => Some(text),
        Some(_) => None,
    }
}

/// The text blocks of a tool result; `None` when the value is no list of blocks.
fn blocks(value: &Value) -> Option<Vec<(&str, &str)>> {
    let list = match value {
        Value::Null => return Some(Vec::new()),
        Value::Array(list) => list,
        _ => return None,
    };
    list.iter()
        .map(|block| {
            let block = object(Some(block))?;
            let field = |name| text(block.and_then(|block| block.get(name)));
            Some((field("type")?, field("text")?))
        })
        .collect()
}

/// The first text block that holds a JSON object.
fn first_object<'a>(blocks: &[(&str, &'a str)]) -> Option<&'a str> {
    blocks.iter().filter(|(kind, _)| *kind == "text").map(|(_, text)| text.trim()).find(|text| text.starts_with('{'))
}

/// The issue object of a tool output: the output itself or the first such object of its blocks.
fn issue_object(output: &str) -> Option<Map<String, Value>> {
    if output.len() > MAX_SNAPSHOT_INPUT_BYTES {
        return None;
    }
    let trimmed = output.trim();
    let parse = |text: &str| serde_json::from_str::<Value>(text).ok();
    let as_object = |value: Value| match value {
        Value::Object(map) => Some(map),
        _ => None,
    };
    if trimmed.starts_with('[') {
        let list = parse(trimmed)?;
        return as_object(parse(first_object(&blocks(&list)?)?)?);
    }
    if !trimmed.starts_with('{') {
        return None;
    }
    let whole = parse(trimmed)?;
    let content = whole.get("content").and_then(blocks).filter(|blocks| !blocks.is_empty());
    match content {
        Some(content) => as_object(parse(first_object(&content)?)?),
        None => as_object(whole),
    }
}

/// The name and group of `fields.status`.
fn status(value: &Value) -> Option<(&str, StatusCategory)> {
    let status = value.as_object()?;
    let name = text(status.get("name"))?.trim();
    let key = object(status.get("statusCategory"))?.map_or(Some(""), |category| text(category.get("key")))?;
    let key: String = key.trim().chars().map(crate::detect::lower).collect();
    let category = match key.as_str() {
        "new" => StatusCategory::Todo,
        "indeterminate" => StatusCategory::InProgress,
        "done" => StatusCategory::Done,
        _ => return None,
    };
    (!name.is_empty() && name.len() <= MAX_STATUS_NAME_BYTES).then_some((name, category))
}

fn assignee(value: Option<&Value>) -> &str {
    let name = object(value).flatten().and_then(|assignee| text(assignee.get("displayName")));
    let name = name.unwrap_or_default().trim();
    if name.len() > MAX_ASSIGNEE_BYTES {
        ""
    } else {
        name
    }
}

/// A number as Go prints a `float64` with `%v`.
fn go_number(number: f64) -> String {
    let scientific = format!("{number:e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else { return scientific };
    let exponent: i32 = exponent.parse().unwrap_or_default();
    if (-4..6).contains(&exponent) {
        return format!("{number}");
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

/// The text of a configured field: a string, number or boolean, or the name an object gives.
fn field_value(value: &Value) -> Option<String> {
    let named = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    match value {
        Value::String(text) => named(text),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => number.as_f64().map(go_number),
        Value::Object(map) => ["displayName", "name", "value"].iter().find_map(|key| map.get(*key).and_then(Value::as_str).and_then(named)),
        Value::Null | Value::Array(_) => None,
    }
}

/// The configured fields by display name. Of two fields with one name the larger id wins.
fn extra_fields(fields: &Map<String, Value>, names: &BTreeMap<&str, &str>, configured: &[String]) -> BTreeMap<String, String> {
    let ids: BTreeMap<&str, &str> = names.iter().map(|(id, display)| (display.trim(), *id)).collect();
    let mut extra = BTreeMap::new();
    for want in configured {
        if extra.len() >= MAX_FIELDS {
            break;
        }
        let value = ids.get(want.as_str()).and_then(|id| fields.get(*id)).and_then(field_value);
        let Some(value) = value else { continue };
        if want.len() <= MAX_FIELD_NAME_BYTES && value.len() <= MAX_FIELD_VALUE_BYTES {
            extra.insert(want.clone(), value);
        }
    }
    extra
}

/// The key and snapshot of a Jira issue in a tool output; `None` for anything else, for a
/// partial issue and for one past the bounds.
pub fn parse_transcript_snapshot(output: &str, configured_fields: &[String], fetched_at: SystemTime) -> Option<(String, Snapshot)> {
    let issue = issue_object(output)?;
    let key = text(issue.get("key"))?.trim();
    let names = object(issue.get("names"))?.map_or_else(
        || Some(BTreeMap::new()),
        |names| names.iter().map(|(id, name)| Some((id.as_str(), text(Some(name))?))).collect::<Option<BTreeMap<_, _>>>(),
    )?;
    let fields = object(issue.get("fields"))??;
    if !is_jira_key(key) {
        return None;
    }
    let title = fields.get("summary")?.as_str()?.trim();
    if title.is_empty() || title.len() > MAX_SNAPSHOT_TITLE_BYTES {
        return None;
    }
    let (status_name, status_category) = status(fields.get("status")?)?;
    let snapshot = Snapshot {
        source: SnapshotSource::Transcript,
        status_name: status_name.to_owned(),
        status_category,
        fetched_at,
        title: title.to_owned(),
        assignee: assignee(fields.get("assignee")).to_owned(),
        fields: extra_fields(fields, &names, configured_fields),
    };
    Some((key.to_owned(), snapshot))
}
