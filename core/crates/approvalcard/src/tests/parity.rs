//! `testdata/parity.json` is what `internal/app` draws and classifies
//! (`approval_card_rust_parity_test.go` keeps it current).

use std::sync::LazyLock;

use serde_json::{json, Value};

use crate::risk::{command_level, path_level, Level};
use crate::unicode::{is_rtl, letter_script, needs_escape};
use crate::{build_card, ApprovalCard, CardAction, QuestionForm, View, ViewOption, ViewQuestion};

static VECTORS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap_or_else(|err| panic!("parity.json: {err}")));

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_string()
}

fn view_option(value: &Value) -> ViewOption {
    ViewOption { id: text(value, "id"), label: text(value, "label"), description: text(value, "description") }
}

fn view(value: &Value) -> View {
    let outcomes = ["allowed_once", "allowed_session", "denied", "cancelled", "unavailable", "expired", "answered"];
    View {
        request_id: text(value, "request_id"),
        incarnation: text(value, "incarnation"),
        session_id: text(value, "session_id"),
        tool: text(value, "tool"),
        kind: text(value, "kind"),
        risk: text(value, "risk"),
        env_tag: text(value, "env_tag"),
        summary: text(value, "summary"),
        detail: text(value, "detail"),
        worker_id: text(value, "worker_id"),
        worker_name: String::new(),
        workspace_id: text(value, "workspace_id"),
        body: text(value, "body"),
        offered_outcomes: list(&value["offered_outcomes"])
            .iter()
            .filter_map(|wanted| outcomes.into_iter().find(|outcome| wanted == outcome))
            .collect(),
        options: list(&value["options"]).iter().map(view_option).collect(),
        grant_scope_label: text(value, "grant_scope_label"),
        questions: list(&value["questions"])
            .iter()
            .map(|q| ViewQuestion {
                question_id: text(q, "question_id"),
                prompt: text(q, "prompt"),
                header: text(q, "header"),
                options: list(&q["options"]).iter().map(view_option).collect(),
                multi_select: q["multi_select"] == true,
                allow_text: q["allow_text"] == true,
                secret: q["secret"] == true,
            })
            .collect(),
    }
}

/// An empty list is Go's nil slice.
fn array(values: Vec<Value>) -> Value {
    if values.is_empty() {
        Value::Null
    } else {
        Value::Array(values)
    }
}

fn action(a: &CardAction) -> Value {
    json!({"ID": a.id, "Label": a.label, "Outcome": a.outcome, "OptionID": a.option_id, "Emphasis": a.emphasis, "Explanation": a.explanation})
}

fn form(q: &QuestionForm) -> Value {
    let options = q.options.iter().map(|o| {
        json!({"ID": o.id, "Label": o.label, "LabelTruncated": o.label_truncated,
            "Description": o.description, "DescriptionTruncated": o.description_truncated})
    });
    let secret = q.secret_form.as_ref().map(|s| {
        json!({"RequirementText": s.requirement_text, "ValueLabel": s.value_label, "ValuePlaceholder": s.value_placeholder,
            "SaveLabel": s.save_label, "NameLabel": s.name_label, "NamePlaceholder": s.name_placeholder, "ScopeLabel": s.scope_label,
            "ScopeGlobalLabel": s.scope_global_label, "ScopeWorkspaceLabel": s.scope_workspace_label, "WorkspaceID": s.workspace_id,
            "EnterModeLabel": s.enter_mode_label, "SavedModeLabel": s.saved_mode_label, "NoSavedSecretsText": s.no_saved_secrets_text})
    });
    json!({"QuestionID": q.question_id, "Header": q.header, "HeaderTruncated": q.header_truncated, "Prompt": q.prompt,
        "PromptTruncated": q.prompt_truncated, "Options": array(options.collect()), "MultiSelect": q.multi_select,
        "AcceptsText": q.accepts_text, "Secret": q.secret, "MaxTextBytes": q.max_text_bytes, "TooLongMessage": q.too_long_message,
        "TextPlaceholder": q.text_placeholder, "Requirement": q.requirement, "SecretForm": secret})
}

fn card(c: &ApprovalCard) -> Value {
    let p = &c.preview;
    json!({"Title": c.title, "Summary": c.summary, "SummaryTruncated": c.summary_truncated,
        "Risk": {"Level": c.risk.level, "Careful": c.risk.careful, "Label": c.risk.label, "Tone": c.risk.tone},
        "Actions": array(c.actions.iter().map(action).collect()),
        "Preview": {"Text": p.text, "Language": p.language, "FullInput": p.full_input, "FullInputIsDetail": p.full_input_is_detail,
            "FullInputOmitted": p.full_input_omitted, "HiddenFieldCount": p.hidden_field_count,
            "HasHiddenCharacters": p.has_hidden_characters, "HasRTLCharacters": p.has_rtl_characters,
            "TextTruncated": p.text_truncated, "FullInputTruncated": p.full_input_truncated},
        "WorkerLabel": c.worker_label, "Prompt": c.prompt, "PromptTruncated": c.prompt_truncated,
        "HasHiddenCharacters": c.has_hidden_characters, "HasRTLCharacters": c.has_rtl_characters, "MixedScript": c.mixed_script,
        "Kind": c.kind, "Heading": c.heading, "Body": c.body, "BodyTruncated": c.body_truncated,
        "Questions": array(c.questions.iter().map(form).collect()), "Cancel": c.cancel.as_ref().map(action),
        "SubmitLabel": c.submit_label, "DenyNoteMaxBytes": c.deny_note_max_bytes, "AnsweringLabel": c.answering_label,
        "TeamProposalNote": c.team_proposal_note})
}

/// The requests whose program the shell picks or only looks like another, or that are no command
/// at all: the Go host shows no risk, this one "Medium risk".
const RAISED: [&str; 3] = ["confirm_homoglyph", "confirm_not_an_object", "confirm_overlay"];

#[test]
fn cards_are_the_go_hosts() {
    let cases = list(&VECTORS["cards"]);
    assert!(cases.len() > 40, "{}", cases.len());
    let mut wrong = Vec::new();
    let mut raised = Vec::new();
    let mut named = Vec::new();
    for case in cases {
        let (mut got, want) = (card(&build_card(&view(&case["view"]))), &case["card"]);
        if got["Risk"] != want["Risk"] && want["Risk"]["Level"] == "unknown" && got["Risk"]["Level"] == "medium" {
            raised.push(case["name"].as_str().unwrap_or_default());
            assert_eq!(got["Risk"], json!({"Level": "medium", "Careful": false, "Label": "Medium risk", "Tone": "warning"}));
            got["Risk"] = want["Risk"].clone();
        }
        // A vendor's own words follow ours where they differ; Go shows ours alone.
        for at in 0..want["Actions"].as_array().map_or(0, Vec::len) {
            let ours = format!("{} (", want["Actions"][at]["Label"].as_str().unwrap_or_default());
            if got["Actions"][at]["Label"].as_str().is_some_and(|label| label.starts_with(&ours)) {
                got["Actions"][at]["Label"] = want["Actions"][at]["Label"].clone();
                named.push(case["name"].as_str().unwrap_or_default());
            }
        }
        if got != *want {
            let fields: Vec<_> = want
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(name, value)| got.get(name.as_str()) != Some(value))
                .map(|(name, value)| format!("{name}: go {value} rust {}", got[name.as_str()]))
                .collect();
            wrong.push(format!("{}: {fields:?}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(raised, RAISED);
    named.dedup();
    assert_eq!(named, ["relayed_acp", "relayed_other_ids"]);
}

fn level(wire: &Value) -> Level {
    match wire.as_str() {
        Some("high") => Level::High,
        Some("medium") => Level::Medium,
        _ => Level::Unknown,
    }
}

#[test]
fn commands_and_paths_are_classified_as_the_go_host_does() {
    for case in list(&VECTORS["commands"]) {
        let command = text(case, "command");
        assert_eq!(command_level(&command), level(&case["level"]), "{command:?}");
    }
    for case in list(&VECTORS["paths"]) {
        let path = text(case, "command");
        assert_eq!(path_level(&path), level(&case["level"]), "{path:?}");
    }
}

fn ranges(name: &str) -> Vec<bool> {
    let mut set = vec![false; 0x11_0000];
    for range in list(&VECTORS[name]) {
        let (low, high) = (range[0].as_u64().unwrap_or(0), range[1].as_u64().unwrap_or(0));
        set[low as usize..=high as usize].fill(true);
    }
    set
}

/// Over all of Unicode: nothing the Go host escapes is shown here, and a character this port
/// escapes and Go shows is one its older tables do not know.
#[test]
fn no_character_is_shown_that_the_go_host_escapes() {
    let (escaped, rtl) = (ranges("escaped"), ranges("rtl"));
    let mut unknown_here = 0;
    for c in '\0'..=char::MAX {
        let at = u32::from(c) as usize;
        if escaped[at] {
            assert!(needs_escape(c), "U+{at:04X} is escaped by Go and shown here");
        } else if needs_escape(c) {
            // The empty note head and the Khitan filler are escaped here though they are old.
            if matches!(c, '\u{1D159}' | '\u{16FE4}') {
                continue;
            }
            assert_eq!(
                unicode_general_category::get_general_category(c),
                unicode_general_category::GeneralCategory::Unassigned,
                "U+{at:04X}"
            );
            unknown_here += 1;
        } else if rtl[at] {
            assert!(is_rtl(c), "U+{at:04X} is right-to-left for Go only");
        } else {
            assert!(!is_rtl(c), "U+{at:04X} is right-to-left here only");
        }
    }
    // Unicode 17 additions, while the general category table is at 16.
    assert!(unknown_here < 6_000, "{unknown_here}");
}

#[test]
fn letters_count_as_the_same_script() {
    use unicode_script::Script;
    let groups = [
        Script::Latin,
        Script::Cyrillic,
        Script::Greek,
        Script::Armenian,
        Script::Cherokee,
        Script::Georgian,
        Script::Hebrew,
        Script::Arabic,
        Script::Han,
        Script::Hangul,
        Script::Devanagari,
        Script::Unknown,
    ];
    for range in list(&VECTORS["scripts"]) {
        let number = |at: usize| range[at].as_u64().unwrap_or(0) as u32;
        let want = groups.get(number(2) as usize - 1).copied();
        for c in (number(0)..=number(1)).filter_map(char::from_u32).filter(|c| !needs_escape(*c)) {
            assert_eq!(letter_script(c), want, "U+{:04X}", u32::from(c));
        }
    }
}
