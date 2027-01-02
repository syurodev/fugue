//! The screen tools of a session over the real registrations.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_uiactions::{
    Answer, At, Draft, Field, Invalid, Kind, Mark, NewResult, Saved, Screen, Target, UiModule, Value, MAX_LIST_BYTES, SESSION_LIMIT,
};
use serde_json::{json, Value as Json};

use super::callers::{envelope, hello, send};
use super::ui::{host, SESSION};
use super::*;
use crate::services::sessiontools::{SessionBinding, TokenGrant};

const LIST: &str = "fugue_ui_list_screens";
const OPEN: &str = "fugue_ui_open";
const PREFILL: &str = "fugue_ui_prefill";
/// What no answer may repeat.
const SENT: &str = "the-value";
const REQUEST: &str = "fugue_ui_request";

struct Session {
    host: Host,
    binding: SessionBinding,
    _grant: TokenGrant,
}

async fn session() -> Session {
    let host = host().await;
    let tokens = host.core.vendors.tokens();
    let (token, grant) = tokens.mint(SESSION, "assistant", "w1").unwrap();
    let binding = tokens.verify(&token).unwrap();
    Session { host, binding, _grant: grant }
}

impl Session {
    /// The answer and whether it is an error.
    async fn call(&self, tool: &str, arguments: &str) -> (Json, bool) {
        let (group, name) = self.host.core.vendors.tokens().groups().find("assistant", tool).unwrap();
        let outcome = group.call(&self.binding, name, arguments.as_bytes().to_vec(), tokio_util::sync::CancellationToken::new()).await;
        (serde_json::from_str(&outcome.text).unwrap(), outcome.is_error)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_session_the_user_opened_has_the_screen_tools() {
    let s = session().await;
    let groups = s.host.core.vendors.tokens().groups();
    let names: Vec<&str> = groups.tools("assistant").iter().map(|tool| tool.name).collect();
    for ui_tool in [LIST, OPEN, PREFILL, REQUEST] {
        assert!(names.contains(&ui_tool), "assistant missing {ui_tool}");
    }
    for role in ["member", "team_manager", ""] {
        let role_names: Vec<&str> = groups.tools(role).iter().map(|tool| tool.name).collect();
        for ui_tool in [LIST, OPEN, PREFILL, REQUEST] {
            assert!(!role_names.contains(&ui_tool), "{role} must not have {ui_tool}");
        }
        assert!(groups.find(role, OPEN).is_none(), "{role}");
    }
    for tool in groups.tools("assistant").into_iter().filter(|t| t.name.starts_with("fugue_ui_")) {
        assert!(serde_json::from_str::<Json>(tool.input_schema).is_ok(), "{}", tool.name);
        assert!(tool.name == LIST || tool.description.contains("Never send a password"), "{}", tool.name);
    }
    let (group, _) = groups.find("assistant", PREFILL).unwrap();
    assert_eq!([LIST, OPEN, PREFILL, REQUEST].map(|tool| group.arguments_limit(tool)), [32 << 10, 32 << 10, 256 << 10, 256 << 10]);
    s.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_names_the_outcome_and_the_field_and_never_a_value() {
    let s = session().await;
    let (answer, is_error) = s.call(OPEN, r#"{"screen":"secrets.list"}"#).await;
    assert_eq!((answer["status"].as_str(), is_error), (Some("no_window"), false));
    for (draft, code, field) in [
        (json!({"name": format!(" {SENT}")}), "invalid_value", Some("name")),
        (json!({"password": SENT}), "secret_field", Some("password")),
        (json!({"port": 1.5}), "invalid_value", Some("port")),
        (json!({(SENT): "a"}), "unknown_field", None),
    ] {
        let (answer, is_error) = s.call(PREFILL, &json!({"screen": "ssh.config", "draft": draft}).to_string()).await;
        assert_eq!((answer["code"].as_str(), answer["field"].as_str(), is_error), (Some(code), field, true), "{answer}");
        assert!(!answer.to_string().contains(SENT) && !answer["next"].as_str().unwrap().is_empty(), "{answer}");
    }
    let (answer, _) = s.call(OPEN, r#"{"screen":"ssh.config","target":{"id":"none"}}"#).await;
    assert_eq!(answer["code"], "target_not_visible");
    s.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn arguments_are_strict_and_count_against_the_limit() {
    let s = session().await;
    let bad = [
        (OPEN, r#"{"screen":"secrets.list","draft":{}}"#),
        (OPEN, r#"{"screen":"secrets.list","more":1}"#),
        (OPEN, r#"{"screen":7}"#),
        (OPEN, r#"{"screen":"secrets.list","target":{"id":1}}"#),
        (OPEN, r#"{"screen":"secrets.list","view":null}"#),
        (OPEN, "not json"),
        (PREFILL, r#"{"screen":"ssh.config"}"#),
        (PREFILL, r#"{"screen":"ssh.config","draft":[]}"#),
        (PREFILL, r#"{"screen":"ssh.config","draft":{},"view":"a"}"#),
        (PREFILL, "[]"),
    ];
    assert_eq!(bad.len(), SESSION_LIMIT);
    for (tool, arguments) in bad {
        let (answer, is_error) = s.call(tool, arguments).await;
        assert_eq!((answer["code"].as_str(), is_error), (Some("invalid_value"), true), "{arguments}: {answer}");
    }
    let (answer, _) = s.call(OPEN, r#"{"screen":"secrets.list"}"#).await;
    assert!(answer["code"] == "rate_limited" && answer["retry_after_seconds"].as_u64() > Some(0), "{answer}");
    // The listing is not limited, and is as strict.
    assert_eq!(s.call(LIST, r#"{"more":1}"#).await.0["code"], "invalid_value");
    assert!(s.call(LIST, "").await.0["modules"].is_array());
    s.host.stop().await;
}

/// A module of three screens as large as its label makes them.
struct Wide {
    id: &'static str,
    label: String,
}

impl UiModule for Wide {
    fn id(&self) -> &'static str {
        self.id
    }

    fn screens(&self) -> Vec<Screen> {
        let leaked = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
        let label = leaked(self.label.clone());
        ["a", "b", "c"]
            .map(|screen| {
                let screen = Screen::new(leaked(format!("{}.{screen}", self.id)), "Wide");
                (0..32).fold(screen, |screen, index| screen.field(Field::new(leaked(format!("f{index}")), label, Kind::Text)))
            })
            .into()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_listing_is_short_for_all_and_full_for_one_and_bounded() {
    let s = session().await;
    let (all, _) = s.call(LIST, "{}").await;
    let modules: Vec<&str> = all["modules"].as_array().unwrap().iter().map(|module| module["module"].as_str().unwrap()).collect();
    assert_eq!(modules, ["database", "secrets", "ssh"]);
    assert!(all.to_string().contains("ssh.config") && !all.to_string().contains("fields"), "{all}");
    let (one, _) = s.call(LIST, r#"{"module":"ssh"}"#).await;
    let screen = &one["screens"][0];
    assert_eq!((screen["needs_vault"].as_bool(), screen["target"][0]["key"].as_str()), (Some(true), Some("id")));
    assert_eq!(screen["fields"][4]["values"], json!(["KEY_FILE", "AGENT", "PASSWORD"]));
    assert_eq!((screen["fields"][1]["kind"].as_str(), screen["fields"][1]["role"].as_str()), (Some("host_name"), Some("endpoint")));
    assert_eq!(s.call(LIST, r#"{"module":"none"}"#).await.0["code"], "unknown_module");
    for (id, length) in [("wide", 500), ("full", 255)] {
        s.host.core.ui.get().unwrap().register(Arc::new(Wide { id, label: "l".repeat(length) })).unwrap();
    }
    let (wide, _) = s.call(LIST, r#"{"module":"wide"}"#).await;
    assert!(wide.to_string().len() <= MAX_LIST_BYTES, "{}", wide.to_string().len());
    assert_eq!((wide["screens"].as_array().unwrap().len(), &wide["omitted"]), (1, &json!(["wide.b", "wide.c"])));
    // What fits whole leaves no room for ids of screens left out.
    let (full, _) = s.call(LIST, r#"{"module":"full"}"#).await;
    let size = full.to_string().len();
    assert!(size > MAX_LIST_BYTES - (4 << 10) && size <= MAX_LIST_BYTES, "{size}");
    assert_eq!((full["screens"].as_array().unwrap().len(), full.get("omitted")), (3, None));
    s.host.stop().await;
}

/// A module whose check cannot be made, or finds no one field to blame.
struct Unready;

impl UiModule for Unready {
    fn id(&self) -> &'static str {
        "unready"
    }

    fn screens(&self) -> Vec<Screen> {
        vec![Screen::new("unready.form", "Unready").field(Field::new("note", "Note", Kind::Text))]
    }

    fn check<'a>(&'a self, _at: At<'a>, draft: &'a Draft, _saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        Box::pin(async move {
            match draft.get("note").and_then(Value::as_text) {
                Some("whole") => Err(Invalid::Whole),
                _ => Err(Invalid::Failed(Error::new(Code::Unavailable, "the-value broke"))),
            }
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e11_a_failure_and_a_draft_that_does_not_fit_say_what_to_do() {
    let s = session().await;
    s.host.core.ui.get().unwrap().register(Arc::new(Unready)).unwrap();
    let (answer, is_error) = s.call(PREFILL, r#"{"screen":"unready.form","draft":{"note":"the-value"}}"#).await;
    assert_eq!((answer["code"].as_str(), is_error), (Some("failed"), true), "{answer}");
    assert!(!answer.to_string().contains("the-value") && !answer["next"].as_str().unwrap().is_empty(), "{answer}");
    let log = s.host.log();
    assert!(log.contains("fields=note result=unavailable") && !log.contains("the-value"), "{log}");
    let (answer, _) = s.call(PREFILL, r#"{"screen":"unready.form","draft":{"note":"whole"}}"#).await;
    assert!(answer["code"] == "invalid_value" && answer.get("field").is_none(), "{answer}");
    assert!(answer["next"].as_str().unwrap().contains("do not fit together"), "{answer}");
    s.host.stop().await;
}

fn mark(host: &Host) -> Option<Mark> {
    host.core.ui.get().unwrap().service.mark(SESSION)
}

/// A result of the session on a screen with no items.
fn keep(host: &Host, mark: Mark) -> Result<String, Error> {
    let (session_id, workspace_id) = (SESSION.to_owned(), "w1".to_owned());
    let content = b"what the tool made".to_vec();
    let made = NewResult { mark, session_id, workspace_id, screen: "secrets.list", target: Target::default(), content };
    host.core.ui.get().unwrap().service.put_result(made)
}

fn refused_as_stale(kept: Result<String, Error>) -> bool {
    kept.is_err_and(|error| error.code() == Code::FailedPrecondition)
}

fn held(host: &Host, id: &str) -> bool {
    host.core.ui.get().unwrap().service.result("secrets", "w1", id).is_some()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_tool_shows_a_result_and_the_event_names_it() {
    let s = session().await;
    let id = keep(&s.host, mark(&s.host).unwrap()).unwrap();
    let mut stream = hello(&s.host, Some("CLIENT_KIND_APP")).await;
    let request = envelope(r#"{"workspaceId":"w1","screens":["secrets.list"]}"#);
    send(&mut stream, "fugue.uiactions.v1.UiActionsService/Watch", "application/connect+json", "", &request).await;
    let head = whole::head(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let open = |id: &str| json!({"screen": "secrets.list", "result_id": id}).to_string();
    let (answer, _) = s.call(OPEN, &open("0000")).await;
    assert_eq!(answer["code"], "unknown_result", "{answer}");
    let (answer, is_error) = s.call(OPEN, &open(&id)).await;
    assert_eq!((answer["status"].as_str(), is_error), (Some("delivered"), false));
    assert!(!answer.to_string().contains("what the tool made"), "{answer}");
    let event = whole::message(&mut stream).await;
    assert!(event.contains(&format!(r#""resultId":"{id}""#)) && event.contains("UI_LOAD_AUTO"), "{event}");
    // A result keeps its own item: none is named beside it.
    for more in [json!({"target": {"id": "a"}}), json!({"view": "a"}), json!({"result_id": 7})] {
        let mut arguments = json!({"screen": "secrets.list", "result_id": id});
        arguments.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let (answer, _) = s.call(OPEN, &arguments.to_string()).await;
        assert_eq!(answer["code"], "invalid_value", "{arguments}");
    }
    let log = s.host.log();
    assert!(!log.contains("what the tool made") && !log.contains(&id), "{log}");
    drop(stream);
    s.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e23_a_lock_of_the_vault_drops_every_result_and_what_was_read_before_it() {
    let s = session().await;
    let before = mark(&s.host).unwrap();
    let id = keep(&s.host, before).unwrap();
    assert!(held(&s.host, &id));
    s.host.core.vault.lock();
    assert!(!held(&s.host, &id), "a result outlived a lock");
    assert!(mark(&s.host).is_none() && refused_as_stale(keep(&s.host, before)));
    // Open again: what was read before the lock stays out.
    s.host.core.vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    assert!(refused_as_stale(keep(&s.host, before)));
    assert!(keep(&s.host, mark(&s.host).unwrap()).is_ok());
    s.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_is_kept_only_in_the_run_its_data_was_read_in() {
    let s = session().await;
    let before = mark(&s.host).unwrap();
    let id = keep(&s.host, before).unwrap();
    // What the runtime calls once the session's token is gone.
    let tokens = s.host.core.vendors.tokens();
    tokens.revoke_session(SESSION);
    (s.host.core.vendors.on_end.get().unwrap())(SESSION);
    assert!(!held(&s.host, &id), "a result outlived its session");
    // A tool of the session that was still running.
    assert!(mark(&s.host).is_none() && refused_as_stale(keep(&s.host, before)));
    // Resumed: the same session in another run.
    let _resumed = tokens.mint(SESSION, "assistant", "w1").unwrap();
    assert!(refused_as_stale(keep(&s.host, before)));
    assert!(keep(&s.host, mark(&s.host).unwrap()).is_ok());
    s.host.stop().await;
}
