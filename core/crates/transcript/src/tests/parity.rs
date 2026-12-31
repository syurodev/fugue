//! Every vector recorded from the Go host: rows and subagents, opened details, and the text readers.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};

use super::support::{difference, go_time, rust_input, whole};
use crate::annotate::{annotate_text, FILE_REF_LINK};
use crate::detail::*;
use crate::fileref::{find_mentions, parse_file_ref};
use crate::row::*;
use crate::subagent::{extract_subagents, SubagentPage, SUBAGENT_WORDING};
use crate::time::{parse_row_time, Zone};
use crate::view::{build_view, fit_storage, Redactor, ViewKind};

struct FixedZone(i32);

impl Zone for FixedZone {
    fn offset_seconds(&self, _: SystemTime) -> i32 {
        self.0
    }
}

struct Mask;

impl Redactor for Mask {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text.contains("SECRET") {
            text.replace("SECRET", "[redacted]").into()
        } else {
            text.into()
        }
    }
}

/// What the Go host answers.
fn as_go(case: &Value) -> Value {
    whole(&case["want"])
}

/// The Go host does not mask the address of a fetched page; this one does (ADR 0010), and the size
/// of the answer counts the masked address.
fn masked_url(case: &Value) -> Value {
    let mut want = as_go(case);
    if case["in"]["redact"] != true {
        return want;
    }
    let Some(Value::String(url)) = want.pointer_mut("/detail/fetched/url") else { return want };
    let masked = url.replace("SECRET", "[redacted]");
    let grown = masked.len() - url.len();
    *url = masked;
    if let Some(size) = want.pointer_mut("/size").filter(|_| grown > 0) {
        *size = Value::from(size.as_u64().unwrap() + grown as u64);
    }
    want
}

/// This host also names a link to a file (FUG-496), which the Go host did not.
fn without_link_refs(mut got: Value) -> Value {
    match &mut got {
        Value::Array(list) => {
            list.retain(|one| one["kind"] != FILE_REF_LINK);
            list.iter_mut().for_each(|one| *one = without_link_refs(one.take()));
        }
        Value::Object(fields) => fields.values_mut().for_each(|one| *one = without_link_refs(one.take())),
        _ => {}
    }
    got
}

/// Runs every case of a vector file and reports the first cases that differ.
fn check(file: &str, expected: impl Fn(&Value) -> Value, run: impl Fn(&Value) -> Value) {
    let cases: Vec<Value> = serde_json::from_str(file).unwrap();
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let want = expected(case);
        let got = whole(&without_link_refs(run(&rust_input(&case["in"]))));
        if let Some(at) = difference(&want, &got, "want") {
            failures.push(format!("case {index} ({}): {at}", case["in"]["reader"]));
        }
    }
    let shown: Vec<&String> = failures.iter().take(12).collect();
    assert!(failures.is_empty(), "{} of {} cases differ: {shown:#?}", failures.len(), cases.len());
}

fn field<T: for<'de> Deserialize<'de> + Default>(input: &Value, key: &str) -> T {
    input.get(key).map_or_else(T::default, |value| T::deserialize(value).unwrap())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Options {
    vendor: String,
    multi_agent_commands: Vec<String>,
    running: bool,
    no_footers: bool,
    known_parents: std::collections::HashMap<String, String>,
    partial_turn: bool,
    resumed: std::collections::HashMap<String, RowItem>,
    older: Vec<RowItem>,
    open_tail_turn: bool,
    text_budget: i32,
}

fn rows_case(input: &Value) -> Value {
    let items: Vec<RowItem> = field(input, "items");
    let given: Options = field(input, "options");
    let offset: i32 = field(input, "zone_seconds");
    let zone: Option<Arc<dyn Zone>> = (offset != 0).then(|| Arc::new(FixedZone(offset)) as Arc<dyn Zone>);
    let options = ProjectOptions {
        vendor: given.vendor,
        multi_agent_commands: given.multi_agent_commands,
        running: given.running,
        no_footers: given.no_footers,
        known_parents: given.known_parents,
        partial_turn: given.partial_turn,
        resumed: given.resumed,
        older: given.older,
        open_tail_turn: given.open_tail_turn,
        tail: false,
        text_budget: given.text_budget,
        zone: zone.clone(),
    };
    let view = extract_subagents(&items, field(input, "fallback"));
    let pages = input.get("pages").and_then(Value::as_array).cloned().unwrap_or_default();
    let transcripts: Vec<Value> = view
        .runs
        .iter()
        .zip(pages)
        .map(|(run, page)| {
            let (older, more) = (page["older"] == true, page["more"] == true);
            let want = view.transcript(&run.id, zone.clone(), SubagentPage { older, more });
            json!({"older": older, "more": more, "want": want})
        })
        .collect();
    json!({"projection": project(&items, &options), "subagents": view, "transcripts": transcripts})
}

/// Where the footer of this host differs from Go's: it names the turn's model in place of
/// `<synthetic>` (ADR 0018), and counts the lead alone, not the calls of a subagent (docs/ports.md).
/// One case of the vectors has each.
fn footers_of_this_host(case: &Value) -> Value {
    let want = as_go(case)
        .to_string()
        .replace("<synthetic> · 1m 0s", "claude-haiku-5 · 1m 0s")
        .replace("claude-opus-5-6-20261001 · 3s", "claude-opus-5-6-20261001 · 1s");
    serde_json::from_str(&want).unwrap()
}

#[test]
fn rows_and_subagents_match_the_go_host() {
    check(include_str!("../../testdata/rows.json"), footers_of_this_host, rows_case);
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap()).collect()
}

/// A text of a vector: itself, or its bytes in hex, after `unit` repeated `times`.
fn source_text(input: &Value, key: &str) -> Vec<u8> {
    let text: String = field(input, key);
    let hex: String = field(input, &format!("{key}_hex"));
    if hex.is_empty() {
        text.into_bytes()
    } else {
        unhex(&hex)
    }
}

#[derive(Deserialize)]
struct Now(#[serde(deserialize_with = "go_time")] Option<SystemTime>);

fn detail_case(input: &Value) -> Value {
    let item: RowItem = field(input, "item");
    let vendor: String = field(input, "vendor");
    let unit: String = field(input, "unit");
    let mut text = unit.repeat(field(input, "times")).into_bytes();
    text.extend(source_text(input, "text"));
    let tool_input = source_text(input, "input");
    let redact: bool = field(input, "redact");
    let source = DetailSource {
        item: &item,
        vendor: &vendor,
        text: &text,
        input: &tool_input,
        full: field(input, "full"),
        now: input.get("now").and_then(|now| Now::deserialize(now).unwrap().0),
        redactor: redact.then_some(&Mask as &dyn Redactor),
        budget: field(input, "budget"),
    };
    build_detail(&source).map_or(Value::Null, |detail| json!({"size": detail.size(), "detail": detail}))
}

#[test]
fn opened_details_match_the_go_host() {
    check(include_str!("../../testdata/detail.json"), masked_url, detail_case);
}

fn time_value(at: SystemTime) -> Value {
    let (seconds, nanos) = match at.duration_since(UNIX_EPOCH) {
        Ok(since) => (i64::try_from(since.as_secs()).unwrap(), since.subsec_nanos()),
        Err(before) => {
            let before: Duration = before.duration();
            let carry = u64::from(before.subsec_nanos() > 0);
            (-i64::try_from(before.as_secs() + carry).unwrap(), (1_000_000_000 - before.subsec_nanos()) % 1_000_000_000)
        }
    };
    json!({"seconds": seconds, "nanos": nanos})
}

fn table_case(text: &str, max_rows: usize) -> Value {
    let Some(table) = parse_tabular(text, max_rows) else { return Value::Null };
    let (csv, copied) = (table.csv(MAX_COPY_BYTES), table.json(MAX_COPY_BYTES));
    let (short, small) = (table.csv(20), table.json(40));
    json!({
        "csv_ok": csv.is_some(), "csv": csv, "json_ok": copied.is_some(), "json": copied,
        "short_ok": short.is_some(), "short": short, "small_ok": small.is_some(), "small": small,
        "table": table,
    })
}

fn text_case(input: &Value) -> Value {
    let reader: String = field(input, "reader");
    let bytes = source_text(input, "text");
    let times: usize = field(input, "times");
    let text = String::from_utf8(bytes).unwrap().repeat(times.max(1));
    let text = text.as_str();
    let number = |prefix: &str| reader.strip_prefix(prefix).and_then(|rest| rest.parse::<usize>().ok());
    if let Some(limit) = number("mentions") {
        let (found, more) = find_mentions(text, limit);
        return json!({"found": found, "more": more});
    }
    if let Some(rows) = number("table") {
        return table_case(text, rows);
    }
    if let Some(kind) = number("view") {
        let kind = [ViewKind::Text, ViewKind::ToolOutput, ViewKind::Diff][kind];
        return json!(build_view(kind, text, &Mask));
    }
    if let Some(limit) = reader.strip_prefix("fit").and_then(|rest| rest.parse::<i64>().ok()) {
        let (stored, truncated, size) = fit_storage(text.as_bytes(), limit);
        return json!({"stored": String::from_utf8_lossy(&stored), "truncated": truncated, "size": size});
    }
    if let Some(status) = reader.strip_prefix("mcpError:") {
        let failure = parse_mcp_error("mcp__x__y", status, text);
        return json!({"ok": failure.is_some(), "error": failure});
    }
    match reader.as_str() {
        "annotate" => json!(annotate_text(text, false)),
        "annotateUser" => json!(annotate_text(text, true)),
        "fileRef" => parse_file_ref(text).map_or_else(|| json!({}), |found| json!({"ok": true, "ref": found})),
        "ansi" => {
            let stripped = strip_ansi(text);
            json!({"text": stripped.text, "spans": stripped.spans})
        }
        "diff" => json!(parse_unified_diff(text, "fallback.txt")),
        "command" => json!(command_title(text)),
        "toolVerb" => json!(classify_tool(text)),
        "pretty" => {
            let pretty = pretty_json(text);
            json!({"ok": pretty.is_some(), "text": pretty})
        }
        "compact" => json!(crate::json::Value::decoded(text.trim()).map(crate::json::compact)),
        "jira" => {
            let card = parse_jira_issue(text);
            json!({"ok": card.is_some(), "card": card})
        }
        "toolInput" => {
            let input = parse_tool_input(text);
            json!({
                "file_path": input.file_path, "command": input.command, "pattern": input.pattern,
                "directory": input.directory, "url": input.url, "description": input.description,
                "start_line": input.start_line, "end_line": input.end_line,
            })
        }
        "duration" => json!(format_duration(text.parse().unwrap())),
        "tokens" => json!(format_token_count(text.parse().unwrap())),
        "time" => parse_row_time(text).map_or(Value::Null, time_value),
        "wording" => json!(SUBAGENT_WORDING),
        "lockedDetail" => json!(Detail::locked()),
        other => panic!("unknown reader {other}"),
    }
}

/// The table the Go host and the GPUI client share.
#[test]
fn durations_match_the_shared_table() {
    let table: Value = serde_json::from_str(include_str!("../../../../../internal/transcript/testdata/format_duration.json")).unwrap();
    let cases = table["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        assert_eq!(format_duration(case["millis"].as_i64().unwrap()), case["want"].as_str().unwrap(), "{case}");
    }
}

#[test]
fn text_readers_match_the_go_host() {
    check(include_str!("../../testdata/text.json"), as_go, text_case);
}
