//! Every recorded Claude session replays to the Go host's golden transcript.

use std::time::{SystemTime, UNIX_EPOCH};

use fugue_transcript::{parse_row_time, validate_update, Content, Item, Kind, Metadata};
use fugue_vendor_contract::{FailureClass, Observation};
use serde_json::{json, Map, Value};

use super::{normalizer, read, testdata};

fn millis(time: Option<SystemTime>) -> Value {
    time.map_or(Value::Null, |t| json!(t.duration_since(UNIX_EPOCH).map_or(-1, |d| d.as_millis() as i64)))
}

fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect::<Map<_, _>>())
}

/// Adds the fields that the Go rendering drops when empty.
fn extend(mut base: Value, optional: Vec<(&str, Value)>) -> Value {
    for (key, value) in optional {
        if value != json!("") && value != Value::Null && value != json!(0) {
            base[key] = value;
        }
    }
    base
}

fn metadata(m: &Metadata) -> Value {
    let ms = |nanos: i64| nanos / 1_000_000;
    match m {
        Metadata::UserMessage(v) => json!({"origin": v.origin}),
        Metadata::AssistantMessage(v) => extend(json!({"model": v.model_id}), vec![("task", json!(v.task_id))]),
        Metadata::Reasoning(v) => extend(json!({"status": v.status}), vec![("task", json!(v.task_id))]),
        Metadata::ToolCall(v) => {
            let mut out = extend(
                json!({"tool": v.tool_name, "status": v.status, "duration_ms": ms(v.duration)}),
                vec![("task", json!(v.task_id)), ("resumes", json!(v.resumes))],
            );
            if let Some(code) = v.exit_code {
                out["exit_code"] = json!(code);
            }
            out
        }
        Metadata::FileChange(v) => {
            extend(json!({"change": v.change, "added": v.added, "removed": v.removed}), vec![("task", json!(v.task_id))])
        }
        Metadata::Plan(v) => json!({"steps": v.steps, "current": v.current}),
        Metadata::Subagent(v) => extend(
            json!({"status": v.status, "task": v.task_id, "background": v.background, "steps": v.steps,
                "last_tool": v.tool_name, "duration_ms": ms(v.duration)}),
            vec![("model", json!(v.model_id))],
        ),
        Metadata::Usage(v) => {
            json!({"input_tokens": v.input_tokens, "output_tokens": v.output_tokens, "cache_tokens": v.cache_tokens, "cost": v.cost})
        }
        Metadata::Quota(v) => {
            let resets = v.resets_at.map_or(json!(""), |t| millis(Some(t)));
            json!({"account": v.account_id, "window": v.window, "used": v.used, "resets_at": resets})
        }
        Metadata::Notice(v) => json!({"level": v.level, "code": v.code}),
        _ => json!({"unknown": true}),
    }
}

fn content(c: &Content) -> Value {
    match c {
        Content::UserMessage(v) => json!({"text": v.text, "attachments": v.attachments}),
        Content::AssistantMessage(v) => json!({"text": v.text}),
        Content::Reasoning(v) => json!({"text": v.text}),
        Content::ToolCall(v) => json!({"title": v.title, "input": v.input, "output": v.output}),
        Content::FileChange(v) => json!({"path": v.path, "old_path": v.old_path, "diff": v.diff}),
        Content::Plan(v) => json!({"steps": v.steps}),
        Content::Subagent(v) => json!({"name": v.name, "description": v.description, "result": v.result}),
        Content::Usage(_) | Content::Quota(_) => json!({}),
        Content::Notice(v) => {
            let mut out = json!({"text": v.text});
            if !v.hook.is_empty() {
                out["hook"] = json!(v.hook);
                out["event"] = json!(v.event);
                out["outcome"] = json!(v.outcome);
            }
            if let Some(code) = v.exit_code {
                out["exit_code"] = json!(code);
            }
            out
        }
        _ => json!({"unknown": true}),
    }
}

fn item(item: &Item) -> Value {
    json!({
        "id": item.id, "turn": item.turn_id, "kind": item.kind.as_str(), "revision": item.revision, "raw": item.raw_ref,
        "metadata": item.metadata.as_ref().map(metadata), "content": item.content.as_ref().map(content),
    })
}

/// The steps of one observation, in the Go driver's order.
pub(super) fn steps(o: &Observation, line: usize, out: &mut Vec<Value>) {
    let mut step = |op: &str, pairs: Vec<(&str, Value)>| {
        let mut all = vec![("line", json!(line)), ("op", json!(op))];
        all.extend(pairs);
        out.push(object(all));
    };
    if let Some(init) = &o.init {
        let commands: Vec<Value> = init.slash_commands.iter().map(|c| json!({"Name": c.name, "Description": c.description})).collect();
        let value = json!({"Version": init.version, "SessionID": init.session_id, "Model": init.model,
            "PermissionMode": init.permission_mode, "SlashCommands": commands});
        step("init", vec![("init", value)]);
    }
    if let Some(r) = &o.control_response {
        step("control_response", vec![("control_response", json!({"RequestID": r.request_id, "Subtype": r.subtype, "Error": r.error}))]);
    }
    if let Some(quota) = &o.quota {
        let windows: Vec<Value> = quota
            .windows
            .iter()
            .map(|w| {
                extend(
                    json!({"Name": w.name, "Utilization": w.utilization, "ResetsAt": millis(w.resets_at), "Status": w.status}),
                    vec![("Group", json!(w.group)), ("Label", json!(w.label))],
                )
            })
            .collect();
        let mut value = json!({"Windows": windows});
        if quota.complete {
            value["Complete"] = json!(true);
        }
        step("quota", vec![("quota", value)]);
    }
    if let Some(end) = &o.turn_end {
        let u = &end.usage;
        let usage = extend(
            json!({"InputTokens": u.input_tokens, "OutputTokens": u.output_tokens, "CacheTokens": u.cache_tokens, "Cost": u.cost}),
            vec![("ThoughtTokens", json!(u.thought_tokens))],
        );
        let failure = match end.failure {
            FailureClass::None => "",
            FailureClass::Auth => "auth",
            FailureClass::Quota => "quota",
            FailureClass::RateLimited => "rate_limited",
        };
        let value = extend(
            json!({"TurnID": end.turn_id, "Outcome": end.outcome, "FailureCode": end.failure_code, "Usage": usage,
                "CredentialExpiresAt": millis(end.credential_expires_at)}),
            vec![("Failure", json!(failure))],
        );
        step("turn_end", vec![("turn_end", value)]);
    }
    if let Some(a) = &o.activity {
        let value = extend(
            json!({"Name": a.name, "ThinkingTokens": a.thinking_tokens}),
            vec![
                ("SubagentParentItemID", json!(a.subagent_parent_item_id)),
                ("SubagentEvents", json!(a.subagent_events)),
                ("BackgroundAgents", json!(a.background_agents)),
            ],
        );
        step("activity", vec![("activity", value)]);
    }
    for record in &o.records {
        step("record", vec![("item", item(record))]);
    }
    for update in &o.updates {
        step("update", vec![("before", item(&update.before)), ("after", item(&update.after))]);
    }
}

/// Times become milliseconds, a nil list is an empty one and every number is compared as a float.
pub(super) fn canonical(key: &str, value: &mut Value) {
    match value {
        Value::Object(map) => map.iter_mut().for_each(|(k, v)| canonical(k, v)),
        Value::Array(list) => list.iter_mut().for_each(|v| canonical("", v)),
        Value::Number(n) => *value = json!(n.as_f64()),
        Value::Null if matches!(key, "SlashCommands" | "attachments" | "steps") => *value = json!([]),
        Value::String(text) if matches!(key, "ResetsAt" | "CredentialExpiresAt" | "resets_at") && !text.is_empty() => {
            let mut time = millis(parse_row_time(text));
            canonical("", &mut time);
            *value = time;
        }
        _ => {}
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Turn {
    before_line: usize,
    turn: String,
    uuid: String,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Sidecar {
    sends: Vec<Turn>,
    steers: Vec<Turn>,
}

fn replay(name: &str) -> Value {
    let sidecar: Sidecar = serde_json::from_str(&read(&format!("fixtures/{name}.turns.json"))).unwrap();
    let mut n = normalizer();
    sidecar.steers.iter().filter(|s| !s.uuid.is_empty()).for_each(|s| n.register_steer("turn-1", &s.uuid));
    let mut sends = sidecar.sends.iter().peekable();
    let (mut out, mut partials, mut notices, mut nested) = (Vec::new(), 0, 0, 0);
    let fixture = read(&format!("fixtures/{name}.jsonl"));
    for (at, line) in fixture.split('\n').filter(|l| !l.trim().is_empty()).enumerate() {
        while let Some(send) = sends.next_if(|s| s.before_line == at + 1) {
            n.begin_turn(&send.turn);
        }
        let o = n.normalize(line.as_bytes()).unwrap();
        o.records.iter().for_each(|r| r.validate().unwrap());
        o.updates.iter().for_each(|u| validate_update(&u.before, &u.after).unwrap());
        partials += usize::from(o.partial.is_some());
        notices += o.records.iter().filter(|r| r.kind == Kind::Notice).count();
        nested = nested.max(o.nested);
        steps(&o, at + 1, &mut out);
    }
    json!({"session": "session-1", "vendor": "claude",
        "summary": {"partials": partials, "nested": nested, "notices": notices}, "steps": out})
}

/// That session is hand-written and has a summary with no boundary before it, which the CLI does not send and which is
/// no compaction here (FUG-674).
fn without_the_summary_of_no_boundary(want: &mut Value) {
    let steps = want["steps"].as_array_mut().unwrap();
    let before = steps.len();
    steps.retain(|step| !(step["op"] == "record" && step["item"]["id"] == "notice-uuid-0017"));
    assert_eq!(before - steps.len(), 1);
    want["summary"]["notices"] = json!(want["summary"]["notices"].as_i64().unwrap() - 1);
}

/// The CLI reports the success of a compaction before its boundary, and the Go host forgot the open row at that report:
/// the boundary then made a second one. Here the open row becomes the compacted one.
fn with_one_row_for_the_compaction(want: &mut Value) {
    let steps = want["steps"].as_array_mut().unwrap();
    let find = |id: &str| steps.iter().position(|step| step["op"] == "record" && step["item"]["id"] == id).unwrap();
    let (running, second) = (find("notice-uuid-0028"), find("notice-uuid-0040"));
    let (before, mut row) = (steps[running]["item"].clone(), steps[second]["item"].clone());
    let one = |item: &mut Value| {
        item["id"] = before["id"].clone();
        item["raw"] = before["raw"].clone();
    };
    one(&mut row);
    // One revision more than the Go row had: the report of the boundary is now an update itself.
    let later = |item: &mut Value| item["revision"] = json!(item["revision"].as_i64().unwrap() + 1);
    later(&mut row);
    steps[second] = json!({"line": steps[second]["line"], "op": "update", "before": before, "after": row});
    for step in &mut steps[second + 1..] {
        for side in ["before", "after"] {
            if step[side]["id"] == "notice-uuid-0040" {
                one(&mut step[side]);
                later(&mut step[side]);
            }
        }
    }
    want["summary"]["notices"] = json!(want["summary"]["notices"].as_i64().unwrap() - 1);
}

/// The Go host ended `requesting` at the replay of the send or at `message_start`, so the words for it were never seen.
/// Here it ends at the first block that draws a row (FUG-711): the report of the end moves from the first line to the
/// second, and what is reported in between still says `requesting`.
fn requesting_until_the_first_row(name: &str, want: &mut Value) {
    let waits: &[(u64, u64)] = match name {
        "claude-2.1.319-session1" => &[(11, 19), (26, 29), (59, 61)],
        "claude-2.1.319-session2-interrupt" => &[(11, 14)],
        "claude-2.1.319-session3-steer" => &[(13, 22), (32, 34)],
        "claude-2.1.319-session4-late-steer" => &[(13, 16), (28, 31)],
        "claude-2.1.331-session1-initialize" => &[(8, 11)],
        "claude-2.1.335-session1-normal" => &[(14, 17)],
        "claude-2.1.336-session1-compact" => &[(12, 15)],
        "claude-2.1.336-session2-interrupt-echo" => &[(12, 16)],
        _ => return,
    };
    let steps = want["steps"].as_array_mut().unwrap();
    let line = |step: &Value| step["line"].as_u64().unwrap();
    for &(from, to) in waits {
        let was = |step: &Value| line(step) == from && step["op"] == "activity" && step["activity"]["Name"] == "";
        let mut end = steps.remove(steps.iter().position(was).unwrap());
        for step in steps.iter_mut().filter(|step| step["op"] == "activity" && line(step) > from && line(step) < to) {
            step["activity"]["Name"] = json!("requesting");
            end["activity"]["ThinkingTokens"] = step["activity"]["ThinkingTokens"].clone();
        }
        end["line"] = json!(to);
        let at = steps.iter().position(|step| line(step) >= to).unwrap_or(steps.len());
        steps.insert(at, end);
    }
}

#[test]
fn recorded_sessions_replay_to_the_go_goldens() {
    let mut names: Vec<String> = std::fs::read_dir(testdata("golden"))
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().to_str()?.strip_suffix(".json").map(str::to_owned))
        .filter(|name| name.starts_with("claude-"))
        .collect();
    names.sort();
    assert!(names.len() >= 13, "{names:?}");
    let mut failed = Vec::new();
    for name in &names {
        let mut want: Value = serde_json::from_str(&read(&format!("golden/{name}.json"))).unwrap();
        let mut got = replay(name);
        if name.ends_with("session3-reconstructed") {
            without_the_summary_of_no_boundary(&mut want);
        }
        if name.ends_with("session1-compact") {
            with_one_row_for_the_compaction(&mut want);
        }
        requesting_until_the_first_row(name, &mut want);
        canonical("", &mut want);
        canonical("", &mut got);
        if want != got {
            let (w, g) = (want["steps"].as_array().unwrap(), got["steps"].as_array().unwrap());
            let at = w.iter().zip(g).position(|(a, b)| a != b).unwrap_or(w.len().min(g.len()));
            failed.push(format!(
                "{name}: {} want steps, {} got; summary {} / {}; first difference at {at}\n want {}\n got  {}",
                w.len(),
                g.len(),
                want["summary"],
                got["summary"],
                w.get(at).unwrap_or(&Value::Null),
                g.get(at).unwrap_or(&Value::Null)
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
