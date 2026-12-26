//! What becomes a card, and what is refused: the CLI is answered for every request with an id.

use serde_json::{json, Value};

use fugue_vendor_contract::{Decision, ServerRequest, ServerRequestKind};

use super::normalizer;
use crate::Normalizer;

fn control(n: &mut Normalizer, id: &str, request: Value) -> Option<ServerRequest> {
    let frame = json!({"type":"control_request","request_id":id,"request":request});
    n.normalize(frame.to_string().as_bytes()).unwrap().server_request
}

fn tool(name: &str, input: Value) -> Value {
    json!({"subtype":"can_use_tool","tool_name":name,"requires_user_interaction":true,"input":input,
        "permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}]})
}

fn answered(n: &mut Normalizer, id: &str, allow: bool) -> String {
    let decision = Decision { allow, message: "No, do not do this".to_owned(), ..Decision::default() };
    String::from_utf8(n.control_answer(id, &decision).unwrap()).unwrap()
}

#[test]
fn a_plan_is_allowed_or_denied_and_never_answered_by_text() {
    let mut n = normalizer();
    let card = control(&mut n, "p1", tool("ExitPlanMode", json!({"plan":"drop the tables"}))).unwrap();
    assert_eq!(card.kind, ServerRequestKind::Confirm);
    assert_eq!(card.options, ["allow", "deny"]);
    assert!(card.detail.reveal().contains("drop the tables") && card.questions.is_empty());
    assert!(answered(&mut n, "p1", true).contains(r#""behavior":"allow""#));
    control(&mut n, "p2", tool("ExitPlanMode", json!({"plan":"drop the tables"}))).unwrap();
    let denied = answered(&mut n, "p2", false);
    assert!(denied.contains(r#""behavior":"deny""#) && !denied.contains(r#""behavior":"allow""#), "{denied}");
}

#[test]
fn a_tool_without_questions_to_show_is_a_confirmation_with_its_whole_input() {
    let mut n = normalizer();
    for (id, name, input) in [("a", "mcp__db__drop_table", json!({"table":"users"})), ("b", "AskUserQuestion", json!({"questions":[]}))] {
        let card = control(&mut n, id, tool(name, input.clone())).unwrap();
        assert_eq!((card.kind, card.summary.as_str(), card.allow_free_text), (ServerRequestKind::Confirm, name, false));
        assert_eq!(card.detail.reveal(), &input.to_string());
        assert_eq!(card.options, ["allow", "deny"]);
        assert!(n.take_refusal().is_none());
    }
}

/// The id and the line of the refusal the last request got.
fn refusal(n: &mut Normalizer) -> (String, String) {
    let (id, line) = n.take_refusal().unwrap();
    let line = String::from_utf8(line).unwrap();
    assert!(line.contains(r#""subtype":"error""#) && !line.contains("allow"), "{line}");
    (id, line)
}

#[test]
fn every_request_that_cannot_be_shown_is_refused() {
    let mut n = normalizer();
    let large = json!({"content":"x".repeat(256 << 10)});
    for (at, request) in [
        json!({"subtype":"request_user_dialog","dialog":{"title":"t"}}),
        json!({"subtype":"elicitation","mcp_server_name":"m","message":"sign in"}),
        json!({"subtype":"hook_callback"}),
        json!({"subtype":"can_use_tool","tool_name":"Write","input":large}),
        json!({"subtype":"can_use_tool","tool_name":1}),
        json!({"subtype":"can_use_tool","tool_use_id":"a\nb"}),
        json!("no object"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("r{at}");
        assert!(control(&mut n, &id, request).is_none(), "{id}");
        assert_eq!(refusal(&mut n).0, id);
        assert!(n.take_refusal().is_none());
    }
    // Without a usable id there is nothing to answer.
    for id in [String::new(), "a\nb".to_owned(), "x".repeat(300)] {
        assert!(control(&mut n, &id, json!({"subtype":"elicitation"})).is_none());
        assert!(n.take_refusal().is_none(), "{id:?}");
    }
    // A file of the size Claude often writes is asked about.
    let written = json!({"subtype":"can_use_tool","tool_name":"Write","input":{"content":"x".repeat(200 << 10)}});
    assert!(control(&mut n, "w", written).is_some() && n.take_refusal().is_none());
}

/// An answer names its request by the id alone: after a second request under it, the answer of
/// the first must carry nothing of either.
#[test]
fn a_second_request_under_an_id_never_lends_its_grant_or_questions_to_the_answer() {
    let bash = |rule: &str| {
        json!({"subtype":"can_use_tool","tool_name":"Bash","input":{},"permission_suggestions":
            [{"type":"addRules","behavior":"allow","destination":"session","rules":[{"toolName":"Bash","ruleContent":rule}]}]})
    };
    let edits = json!({"subtype":"can_use_tool","tool_name":"Edit","input":{},
        "permission_suggestions":[{"type":"setMode","mode":"acceptEdits","destination":"session"}]});
    let ask = |text: &str| {
        json!({"subtype":"can_use_tool","tool_name":"AskUserQuestion","requires_user_interaction":true,
            "input":{"questions":[{"question":text,"header":"h","multiSelect":false,"options":[{"label":"yes","description":""}]}]}})
    };
    let again = [
        (bash("ls:*"), edits),
        (bash("ls:*"), bash("rm:*")),
        (ask("Keep the tables?"), ask("Drop the tables?")),
        (bash("ls:*"), json!({"subtype":"elicitation"})),
        (json!({"subtype":"elicitation"}), bash("ls:*")),
        (bash("ls:*"), json!("no object")),
    ];
    let mut n = normalizer();
    for (at, (first, second)) in again.into_iter().enumerate() {
        let id = format!("r{at}");
        control(&mut n, &id, first);
        n.take_refusal();
        assert!(control(&mut n, &id, second).is_none(), "{id}: the second is shown to nobody");
        assert!(!n.grants_edits(&id), "{id}");
        assert_eq!(refusal(&mut n).0, id);
        let answers = [("q1".to_owned(), vec!["yes".to_owned()])].into();
        let decision = Decision { allow: true, allow_session: true, answers, ..Decision::default() };
        let line = String::from_utf8(n.control_answer(&id, &decision).unwrap()).unwrap();
        assert!(line.contains(r#""subtype":"error""#), "{id}: {line}");
        assert!(!line.contains("allow") && !line.contains("tables"), "{id}: {line}");
    }
}
