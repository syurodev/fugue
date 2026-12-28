//! The Go host's own output for hand-written frames, decisions and requests (vectors.json, made by
//! `rust_parity_test.go`).

use std::collections::BTreeMap;

use fugue_vendor_contract::{Attachment, Decision, ServerRequest, ServerRequestKind};
use serde_json::{json, Value};

use super::golden::{canonical, steps};
use super::{normalizer, read};
use crate::{control_request, user_message, ControlRequest};

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Answer {
    request_id: String,
    allow: bool,
    message: String,
    answers: Option<BTreeMap<String, Vec<String>>>,
    cancelled: bool,
    failed: bool,
    allow_session: bool,
}

fn vectors() -> Value {
    serde_json::from_str(&read("rust/vectors.json")).unwrap()
}

/// The request under the Go field names, with what Go omits left out.
fn request(r: &ServerRequest) -> Value {
    let kind = match r.kind {
        ServerRequestKind::Confirm => "confirm",
        ServerRequestKind::Question => "question",
    };
    let list = |items: Vec<Value>| if items.is_empty() { Value::Null } else { Value::Array(items) };
    let mut out = json!({"RequestID": r.request_id, "TurnID": r.turn_id, "ItemID": r.item_id, "Method": r.method, "Kind": kind,
        "Summary": r.summary, "Detail": r.detail.reveal(), "Options": list(r.options.iter().map(|o| json!(o)).collect()),
        "QuestionOptions": null, "AllowFreeText": r.allow_free_text});
    if !r.option_details.is_empty() {
        let details = r.option_details.iter().map(|o| {
            let mut detail = json!({"id": o.id, "name": o.name});
            if !o.kind.is_empty() {
                detail["kind"] = json!(o.kind);
            }
            detail
        });
        out["OptionDetails"] = list(details.collect());
    }
    if !r.questions.is_empty() {
        let questions = r.questions.iter().map(|q| {
            let options = q.options.iter().map(|o| json!({"Key": o.key, "Label": o.label, "Description": o.description})).collect();
            json!({"ID": q.id, "Header": q.header, "Question": q.question, "Options": list(options), "Secret": q.secret,
                "MultiSelect": q.multi_select})
        });
        out["Questions"] = list(questions.collect());
    }
    out
}

/// Drops what has no counterpart here and names every empty list the same way.
fn prune(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("ExpiresAt");
            map.values_mut().for_each(prune);
        }
        Value::Array(list) if list.is_empty() => *value = Value::Null,
        Value::Array(list) => list.iter_mut().for_each(prune),
        _ => {}
    }
}

/// A tool that needs the person and has no questions to show is a confirmation, where the Go host
/// makes a question of the tool's name; and a dialog is refused, with a notice.
fn go_defects_of_the_person(name: &str, go: (&mut Value, &mut Value), own: (&mut Vec<Value>, &mut Vec<Value>)) {
    let (go_steps, go_requests) = go;
    let (steps, requests) = own;
    if name == "ask" {
        let mut confirmed = 0;
        for request in go_requests.as_array_mut().into_iter().flatten() {
            if ["q2", "q3", "q4", "q6"].map(Value::from).contains(&request["RequestID"]) {
                assert_eq!(request["Kind"], "question");
                request["Kind"] = json!("confirm");
                confirmed += 1;
            }
        }
        assert_eq!(confirmed, 4, "{name}: the questions of the Go host without any");
    }
    if name == "dialog" {
        let notice = |step: &Value, kind: &str| {
            let item = step.get("item").or_else(|| step.get("after"));
            let text = item.and_then(|item| item["content"]["text"].as_str());
            text.is_some_and(|text| text.starts_with(&format!("control_request/{kind}")))
        };
        // The Go host relays both dialogs; here they are notices.
        assert_eq!(go_requests.as_array().map(Vec::len), Some(2), "{name}");
        // Here a tool input of 40 KiB is asked about; the Go host gives only a notice.
        assert_eq!(requests.iter().map(|r| r["RequestID"].clone()).collect::<Vec<_>>(), ["d4"], "{name}");
        *go_requests = Value::Null;
        requests.clear();
        let before = steps.len();
        steps.retain(|step| !notice(step, "request_user_dialog"));
        assert_eq!(before - steps.len(), 3, "{name}: our notices of the dialogs");
        let mut dropped = 0;
        if let Some(list) = go_steps.as_array_mut() {
            let before = list.len();
            list.retain(|step| !notice(step, "request_user_dialog") && !notice(step, "can_use_tool"));
            dropped = before - list.len();
        }
        assert_eq!(dropped, 2, "{name}: the notices of the Go host");
    }
}

/// What the real CLI showed and the Go host does not follow (ADR 0018): it takes a status that only
/// names the mode for a request, and shows the echo of an interrupt during a tool call as a frame it
/// does not know. Here both are silent, and the mode is reported.
fn go_defects_of_the_real_cli(name: &str, go_steps: &mut Value) {
    if name != "real/cli" {
        return;
    }
    let shown: Vec<(u64, &str)> =
        go_steps.as_array().into_iter().flatten().map(|s| (s["line"].as_u64().unwrap(), s["op"].as_str().unwrap())).collect();
    assert_eq!(shown, [(1, "activity"), (2, "activity"), (2, "record")], "{name}: the steps of the Go host");
    *go_steps = Value::Null;
}

/// The Go host forgets an open compaction at any output and at a blank status, and its row runs for ever. Here the
/// row stays open until the CLI or its turn says how it ended (ADR 0018): one update more in two scenarios.
fn compactions_kept_open(name: &str, go_steps: &mut Value) {
    let (line, id, raw, said) = match name {
        "more/activity" => (12, "notice-f", "f", "Compaction did not finish"),
        "more/compacting" => (7, "notice-s4", "s4", "nope"),
        _ => return,
    };
    let row = |code: &str, level: &str, text: &str, revision: u64| {
        let metadata = json!({"code": code, "level": level});
        json!({"content": {"text": text}, "id": id, "kind": "notice", "metadata": metadata, "raw": raw, "revision": revision, "turn": "turn-1"})
    };
    let list = go_steps.as_array_mut().unwrap();
    let at = list.iter().position(|step| step["line"].as_u64() > Some(line)).unwrap_or(list.len());
    let (before, after) = (row("status", "info", "compacting", 0), row("compact_failed", "warning", said, 1));
    list.insert(at, json!({"line": line, "op": "update", "before": before, "after": after}));
}

/// What the Go host does with no open turn, and between two compactions (FUG-674). It emits a notice or a quota figure
/// with no turn, which its host then drops; here they wait for the next turn. It takes every message the CLI wrote
/// itself for a compaction summary; here only the one after a boundary is.
fn go_defects_between_turns(name: &str, go_steps: &mut Value) {
    let (turnless, synthetic) = match name {
        "failures" => (6, 0),
        "more/resume" => (1, 0),
        "more/userecho" => (0, 1),
        _ => (0, 0),
    };
    let mut removed = (0, 0);
    if let Some(list) = go_steps.as_array_mut() {
        list.retain(|step| {
            let item = &step["item"];
            let waits = step["op"] == "record" && item["turn"] == "" && (item["kind"] == "notice" || item["kind"] == "quota");
            let summary = name == "more/userecho" && item["raw"] == "u3";
            removed.0 += usize::from(waits);
            removed.1 += usize::from(summary);
            !waits && !summary
        });
    }
    assert_eq!(removed, (turnless, synthetic), "{name}: the steps of the Go host between turns");
}

/// A denial without a note has an empty message in the Go host, which the API then refuses for the
/// rest of the conversation (ADR 0018): the expected line says the sentence sent here. Returns how
/// many lines had one.
fn denials_without_a_note(wrote: &mut Value) -> usize {
    let mut rewritten = 0;
    for line in wrote.as_array_mut().into_iter().flatten() {
        let Some(text) = line.as_str().filter(|text| text.contains(r#""behavior":"deny","message":"""#)) else { continue };
        *line = json!(text.replace(r#""message":"""#, r#""message":"The user declined this request.""#));
        rewritten += 1;
    }
    rewritten
}

/// Where this adapter is stricter than the Go host (ADR 0015): the Go output of one scenario is
/// rewritten, and every rewrite has to find what it replaces.
fn go_defects(name: &str, requests: &mut Value) {
    let hint = "Allow for this session, per the vendor's own suggestion";
    // How many session grants of the Go host name what they grant, and how many it offers for
    // suggestions that grant nothing.
    let (grants, empty) = match name {
        "permission" => (2, 1),
        "cancel" => (1, 0),
        _ => (0, 0),
    };
    let (mut named, mut dropped) = (0, 0);
    for request in requests.as_array_mut().into_iter().flatten() {
        let nothing = request["RequestID"] == "c3";
        if let Some(options) = request.get_mut("OptionDetails").and_then(Value::as_array_mut) {
            for option in options.iter_mut() {
                if option["kind"] == hint && !nothing {
                    option["kind"] = json!("This session: Bash(ls:*)");
                    named += 1;
                }
            }
            if nothing {
                options.retain(|option| option["id"] != "allow_session");
                request["Options"] = json!(["allow", "deny"]);
                dropped += 1;
            }
        }
    }
    assert_eq!((named, dropped), (grants, empty), "{name}: the session grants of the Go host");
}

#[test]
fn scenarios_normalize_and_answer_as_go_does() {
    let vectors = vectors();
    let scenarios = vectors["scenarios"].as_array().unwrap();
    assert!(scenarios.len() > 30);
    let mut failed = Vec::new();
    let mut declined = 0;
    for scenario in scenarios {
        let name = scenario["name"].as_str().unwrap();
        let mut n = normalizer();
        n.begin_turn("turn-1");
        let (mut got, mut requests) = (Vec::new(), Vec::new());
        for (at, line) in scenario["lines"].as_array().unwrap().iter().enumerate() {
            let o = n.normalize(line.as_str().unwrap().as_bytes()).unwrap();
            o.records.iter().for_each(|r| r.validate().unwrap());
            steps(&o, at + 1, &mut got);
            requests.extend(o.server_request.as_ref().map(request));
        }
        let answers: Vec<Answer> = serde_json::from_value(scenario["answers"].clone()).unwrap_or_default();
        let wrote: Vec<Value> = answers
            .into_iter()
            .map(|a| {
                let decision = Decision {
                    allow: a.allow,
                    message: a.message,
                    answers: a.answers.unwrap_or_default(),
                    cancelled: a.cancelled,
                    failed: a.failed,
                    allow_session: a.allow_session,
                };
                json!(String::from_utf8(n.control_answer(&a.request_id, &decision).unwrap()).unwrap())
            })
            .collect();
        let mut expected = scenario["requests"].clone();
        let mut expected_steps = scenario["steps"].clone();
        go_defects(name, &mut expected);
        go_defects_of_the_real_cli(name, &mut expected_steps);
        go_defects_between_turns(name, &mut expected_steps);
        compactions_kept_open(name, &mut expected_steps);
        let mut expected_wrote = scenario["wrote"].clone();
        declined += denials_without_a_note(&mut expected_wrote);
        go_defects_of_the_person(name, (&mut expected_steps, &mut expected), (&mut got, &mut requests));
        let mut pairs = [
            ("steps", expected_steps, Value::Array(got)),
            ("requests", expected, Value::Array(requests)),
            ("wrote", expected_wrote, Value::Array(wrote)),
        ];
        for (what, want, got) in &mut pairs {
            for value in [&mut *want, &mut *got] {
                canonical(what, value);
                prune(value);
                // A nil list of steps and an empty one are the same.
                if value.as_array().is_some_and(Vec::is_empty) {
                    *value = Value::Null;
                }
            }
            if want != got {
                let empty = Vec::new();
                let (w, g) = (want.as_array().unwrap_or(&empty), got.as_array().unwrap_or(&empty));
                let at = w.iter().zip(g).position(|(a, b)| a != b).unwrap_or(w.len().min(g.len()));
                let cut = |v: Option<&Value>| v.map(|v| v.to_string().chars().take(700).collect::<String>());
                failed.push(format!(
                    "{name} {what} [{at}] of {}/{}\n want {:?}\n got  {:?}",
                    w.len(),
                    g.len(),
                    cut(w.get(at)),
                    cut(g.get(at))
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{} differences\n{}", failed.len(), failed.join("\n"));
    assert_eq!(declined, 1, "the vectors' denials without a note");
}

#[test]
fn written_frames_match_go_byte_for_byte() {
    let text = "a <b> & \"c\" \u{2028}\n\u{e9}";
    let files = [
        Attachment { name: "p.png".into(), media_type: "image/webp".into(), data: vec![0, 1, 2, 250].into() },
        Attachment { name: "d.pdf".into(), media_type: "application/pdf".into(), data: b"%PDF-".to_vec().into() },
    ];
    use ControlRequest as C;
    let controls = [
        ("interrupt", "req-interrupt-turn-1", C::Interrupt { cancel_queued: false }),
        ("interrupt_queued", "req-interrupt-1", C::Interrupt { cancel_queued: true }),
        ("mode", "req-mode-1", C::SetPermissionMode { mode: "plan" }),
        ("model", "req-model-1", C::SetModel { model: "opus[1m]" }),
        ("model_default", "req-model-2", C::SetModel { model: "" }),
        ("usage", "req-usage-1", C::GetContextUsage),
        ("cancel_async", "req-task-1", C::CancelAsyncMessage { uuid: "u" }),
        ("stop_task", "req-task-2", C::StopTask { task_id: "t<1>" }),
        ("background", "req-task-3", C::BackgroundTasks { tool_use_id: "toolu" }),
        ("title", "req-title-1", C::GenerateSessionTitle { description: text, persist: true }),
        ("effort", "req-effort-1", C::ApplyFlagSettings(Some("high"))),
        ("effort_default", "req-effort-2", C::ApplyFlagSettings(None)),
        ("settings", "req-effort-3", C::GetSettings),
        ("mcp_status", "req-mcp-1", C::McpStatus),
        ("mcp_reconnect", "req-mcp-2", C::McpReconnect { name: "s" }),
        ("mcp_toggle", "req-mcp-3", C::McpToggle { name: "s", enabled: false }),
        ("mcp_authenticate", "req-mcp-4", C::McpAuthenticate { name: "s" }),
        ("mcp_callback", "req-mcp-5", C::McpOauthCallbackUrl { name: "s", callback_url: "http://h/?a=1&b=2" }),
        ("initialize", "req-init-1", C::Initialize),
    ];
    let mut got: BTreeMap<&str, Vec<u8>> = controls.iter().map(|(name, id, r)| (*name, control_request(id, r).unwrap())).collect();
    got.insert("user_empty_text", user_message("", "", &files[..1]).unwrap());
    got.insert("user_no_content", user_message("u0", "", &[]).unwrap());
    got.insert("user_with_content", user_message("u1", text, &files).unwrap());
    let want = vectors();
    let want = want["frames"].as_object().unwrap();
    assert_eq!(want.len(), got.len());
    for (name, bytes) in got {
        assert_eq!(String::from_utf8(bytes).unwrap(), want[name].as_str().unwrap(), "{name}");
    }
}
