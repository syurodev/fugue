//! A request the user starts, over the real owner of entries, vault, transcripts and socket.

use std::sync::Arc;
use std::time::Duration;

use fugue_interaction::Kind as Entry;
use fugue_proto::generated::fugue::interaction::v1 as interactionpb;
use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::uiactions::v1 as pb;
use fugue_uiactions::{Action, Draft, Field, Kind, Outcome as Ran, Screen, Started, Target, UiModule, Value};
use serde_json::{json, Value as Json};

use super::ui::{host, SESSION};
use super::*;
use crate::services::sessiontools::{Later, SessionBinding, TokenGrant, ToolGroup, UiTools};

const TOOL: &str = "fugue_ui_request";
const SECRET: &str = "the-stored-value-123";
const ASK: &str = r#"{"action":"asker.send","draft":{"note":"marked-note"}}"#;

struct Asker;

impl UiModule for Asker {
    fn id(&self) -> &'static str {
        "asker"
    }

    fn screens(&self) -> Vec<Screen> {
        vec![Screen::new("asker.form", "Asker").field(Field::new("note", "Note", Kind::Text))]
    }

    fn actions(&self) -> Vec<Action> {
        vec![Action::new("asker.send", "Send", "asker.form").count("sent")]
    }

    fn describe(&self, _action: &str, _target: &Target, draft: &Draft) -> String {
        format!("Send {}.", draft.get("note").and_then(Value::as_text).unwrap_or("it"))
    }
}

impl Client {
    async fn get_request(&self, id: &str) -> Result<pb::GetRequestResponse, CallError> {
        let request = pb::GetRequestRequest { request_id: id.to_owned(), ..Default::default() };
        self.0.unary("/fugue.uiactions.v1.UiActionsService/GetRequest", request, Some(DEADLINE)).await
    }
}

struct Agent {
    host: Host,
    binding: SessionBinding,
    _grant: TokenGrant,
}

async fn agent() -> Agent {
    let host = host().await;
    host.core.ui.get().unwrap().register(Arc::new(Asker)).unwrap();
    let tokens = host.core.vendors.tokens();
    let (token, grant) = tokens.mint(SESSION, "assistant", "w1").unwrap();
    let binding = tokens.verify(&token).unwrap();
    Agent { host, binding, _grant: grant }
}

impl Agent {
    /// One call as the session tool service makes it, without the wait it may ask for.
    async fn call(&self, arguments: &str) -> (Option<Json>, Option<Later>) {
        let (group, name) = self.host.core.vendors.tokens().groups().find("assistant", TOOL).unwrap();
        let outcome = group.call(&self.binding, name, arguments.as_bytes().to_vec(), tokio_util::sync::CancellationToken::new()).await;
        // As the service does once the answer is on its way.
        if let Some(sent) = outcome.sent {
            sent();
        }
        (serde_json::from_str(&outcome.text).ok(), outcome.later)
    }

    async fn answer(&self, arguments: &str) -> Json {
        self.call(arguments).await.0.unwrap()
    }

    /// Asks, and gives the id with what the call still waits for.
    async fn ask(&self) -> (String, Later) {
        let (text, later) = self.call(ASK).await;
        let later = later.unwrap_or_else(|| panic!("refused: {text:?}"));
        let then: Json = serde_json::from_slice(&later.arguments).unwrap();
        (then["request_id"].as_str().unwrap().to_owned(), later)
    }

    /// The rest of a call, once its wait is over.
    async fn finish(&self, later: Later) -> Json {
        later.ready.await;
        self.answer(std::str::from_utf8(&later.arguments).unwrap()).await
    }

    async fn state(&self, id: &str) -> Json {
        self.answer(&json!({ "request_id": id }).to_string()).await
    }

    /// The module's service, as the app's click reaches it.
    async fn start(&self, id: &str, note: &str) -> Result<fugue_uiactions::Running, fugue_platform::errcode::Code> {
        let ui = self.host.core.ui.get().unwrap();
        let draft = Draft::from([("note".to_owned(), Value::Text(note.to_owned()))]);
        let started = Started { action: "asker.send", workspace: "w1", target: Target::default(), draft, user_filled: Vec::new() };
        ui.service.start(id, started).await.map_err(|error| error.code())
    }

    fn waiting(&self) -> Vec<fugue_interaction::Ticket> {
        self.host.core.approvals.pending()
    }
}

fn denial(incarnation: &str, id: &str) -> interactionpb::AnswerRequest {
    interactionpb::AnswerRequest {
        command_id: format!("no-{id}"),
        incarnation: incarnation.to_owned(),
        request_id: id.to_owned(),
        outcome: "denied".to_owned(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e19_asking_puts_one_entry_before_the_user_and_runs_nothing() {
    let agent = agent().await;
    let app = agent.host.app().await;
    let (id, later) = agent.ask().await;
    let [entry] = agent.waiting().try_into().ok().unwrap();
    let (request, binding) = (&entry.request, &entry.request.binding);
    assert_eq!((entry.request_id.as_str(), request.kind, request.risk.as_str()), (id.as_str(), Entry::Action, "write"));
    assert_eq!((request.summary.as_str(), request.body.as_str()), ("Send", "Send marked-note."));
    assert_eq!((binding.session_id.as_str(), binding.workspace_id.as_str(), binding.tool_name.as_str()), (SESSION, "w1", TOOL));
    let waiting = agent.state(&id).await;
    assert_eq!(waiting["state"], "waiting");
    assert!(waiting["next"].as_str().unwrap().contains("send the very same call again"), "{waiting}");
    let (group, name) = agent.host.core.vendors.tokens().groups().find("assistant", "fugue_ui_list_screens").unwrap();
    let listed = group.call(&agent.binding, name, Vec::new(), tokio_util::sync::CancellationToken::new()).await.text;
    assert!(listed.contains(r#""actions":["asker.send"]"#), "{listed}");

    // A window opened later gets the same screen.
    let event = app.get_request(&id).await.unwrap();
    let event = event.event.as_option().unwrap();
    assert_eq!(
        (event.screen.as_str(), event.request_id.as_str(), event.draft[0].value.as_str()),
        ("asker.form", id.as_str(), "marked-note")
    );
    let now = agent.host.core.vault.snapshot();
    assert_eq!((event.vault_incarnation.as_str(), event.vault_revision), (now.incarnation.as_str(), now.revision));
    let action = event.action.as_option().unwrap();
    assert_eq!(
        (action.id.as_str(), action.label.as_str(), action.effect.as_known()),
        ("asker.send", "Send", Some(pb::UiEffect::UI_EFFECT_CHANGE))
    );
    assert!(action.tells.contains("sent") && action.tells_when_edited.contains("you changed"));

    let listed = app.list_pending(Default::default()).await.unwrap();
    assert_eq!((listed.requests[0].kind.as_str(), listed.requests[0].offered_outcomes.as_slice()), ("action", &["denied".to_owned()][..]));
    app.answer(denial(&listed.requests[0].incarnation, &id)).await.unwrap();
    // The layer has heard it with the answer; asked first, as a wait that is never woken only hangs.
    assert_eq!(app.get_request(&id).await.unwrap_err().code, "not_found");
    let answer = agent.finish(later).await;
    assert_eq!((answer["state"].as_str(), answer["request_id"].as_str()), (Some("declined"), Some(id.as_str())));
    assert!(answer["next"].as_str().unwrap().contains("nothing ran"), "{answer}");
    assert!(agent.host.log().contains("action=asker.send stage=ended result=declined"));
    agent.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e20_the_outcome_comes_from_the_module_and_the_host_masks_it() {
    let agent = agent().await;
    let app = agent.host.app().await;
    let stored = secretspb::PutSecretRequest {
        command_id: "c1".to_owned(),
        scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: "stored".to_owned(),
        value: SECRET.as_bytes().to_vec(),
        ..Default::default()
    };
    app.put_secret(stored).await.unwrap();
    let (id, later) = agent.ask().await;
    let incarnation = agent.waiting()[0].incarnation.clone();
    let running = agent.start(&id, "edited-note").await.unwrap();
    assert!(agent.waiting().is_empty(), "a started one no longer waits");
    assert!(agent.start(&id, "edited-note").await.is_err());
    assert_eq!(app.answer(denial(&incarnation, &id)).await.unwrap_err().code, "failed_precondition");
    running.progress(&format!("sending {SECRET}"));
    let answer = agent.state(&id).await;
    assert_eq!((answer["state"].as_str(), answer["edited"][0]["value"].as_str()), (Some("running"), Some("edited-note")));
    assert!(!answer.to_string().contains(SECRET), "{answer}");
    running.finish(Ran::failed("refused", format!("{SECRET} was refused")).count("sent", 0));
    let answer = agent.finish(later).await;
    assert_eq!((answer["state"].as_str(), answer["outcome"]["error"]["code"].as_str()), (Some("done"), Some("refused")));
    let message = answer["outcome"]["error"]["message"].as_str().unwrap();
    assert!(message.ends_with("was refused") && !answer.to_string().contains(SECRET), "{answer}");

    let log = agent.host.log();
    for line in ["stage=made result=waiting", "stage=started result=running", "stage=ended result=failed"] {
        assert!(log.contains(&format!("action=asker.send {line}")), "{line}: {log}");
    }
    assert!(!log.contains("marked-note") && !log.contains("edited-note") && !log.contains(SECRET), "{log}");
    agent.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e21_a_call_whose_time_runs_out_says_the_request_still_runs() {
    let agent = agent().await;
    let ui = Arc::clone(agent.host.core.ui.get().unwrap());
    let group = UiTools { ui, wait: Duration::ZERO };
    let later = group.call(&agent.binding, TOOL, ASK.as_bytes().to_vec(), tokio_util::sync::CancellationToken::new()).await.later.unwrap();
    let id = agent.waiting()[0].request_id.clone();
    let running = agent.start(&id, "marked-note").await.unwrap();
    let answer = agent.finish(later).await;
    assert_eq!(answer["state"], "running");
    assert!(answer["next"].as_str().unwrap().contains("send the very same call again"), "{answer}");
    drop(running);
    let answer = agent.state(&id).await;
    assert_eq!(answer["state"], "outcome_unknown");
    assert!(answer["next"].as_str().unwrap().contains("Never run it again without asking"), "{answer}");
    agent.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e22_a_cut_call_rejoins_its_request_and_an_unknown_id_says_nothing_of_the_run() {
    let agent = agent().await;
    let (id, later) = agent.ask().await;
    drop(later);
    assert_eq!(agent.waiting().len(), 1, "a lost call cancels nothing");
    let (again, later) = agent.ask().await;
    assert_eq!((again, agent.waiting().len()), (id.clone(), 1));
    agent.start(&id, "marked-note").await.unwrap().finish(Ran::ok().count("sent", 1));
    drop(later);
    // Done and not heard: the same call gets it, and a new one only after that.
    let (same, later) = agent.ask().await;
    assert_eq!(same, id);
    assert_eq!(agent.finish(later).await["outcome"]["counts"]["sent"], 1);
    let (new, _later) = agent.ask().await;
    assert_ne!(new, id);
    let answer = agent.state("never-made").await;
    assert_eq!(answer["code"], "unknown_request");
    assert!(answer["next"].as_str().unwrap().contains("does NOT mean the action did not run"), "{answer}");
    for bad in [r#"{"request_id":"x","action":"asker.send"}"#, r#"{"request_id":7}"#, "{}"] {
        assert_eq!(agent.answer(bad).await["code"], "invalid_value", "{bad}");
    }
    agent.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e23_a_lock_a_stop_and_the_end_of_the_session_withdraw_what_waits() {
    let agent = agent().await;
    let app = agent.host.app().await;
    let relay = agent.host.core.approvals.relay();

    // A lock drops the texts of what already ran.
    let (id, later) = agent.ask().await;
    agent.start(&id, "marked-note").await.unwrap().finish(Ran::failed("refused", "detail-of-the-run"));
    agent.host.core.vault.lock();
    agent.host.unlock(&app).await;
    let answer = agent.finish(later).await;
    assert_eq!((answer["state"].as_str(), answer["outcome"]["error"]["message"].as_str()), (Some("done"), Some("")), "{answer}");

    let (id, later) = agent.ask().await;
    agent.host.core.vault.lock();
    assert_eq!(agent.finish(later).await["state"], "withdrawn");
    assert_eq!(app.get_request(&id).await.unwrap_err().code, "not_found");
    assert_eq!(agent.answer(ASK).await["code"], "vault_locked");
    agent.host.unlock(&app).await;

    // A stop takes back what waits; what was started goes on.
    let (id, later) = agent.ask().await;
    let running = agent.start(&id, "marked-note").await.unwrap();
    relay.user_stopped(SESSION);
    assert_eq!(agent.state(&id).await["state"], "running");
    running.finish(Ran::ok());
    assert_eq!(agent.finish(later).await["state"], "done");
    let (id, later) = agent.ask().await;
    relay.user_stopped(SESSION);
    assert_eq!(agent.finish(later).await["state"], "withdrawn");
    assert!(agent.start(&id, "marked-note").await.is_err());

    // The end of a session withdraws at the owner; then the layer drops what it kept.
    let (id, later) = agent.ask().await;
    relay.end_session(SESSION);
    assert!(agent.waiting().is_empty());
    assert_eq!(agent.finish(later).await["state"], "withdrawn");
    agent.host.core.ui.get().unwrap().end_session(SESSION);
    assert_eq!(agent.state(&id).await["code"], "unknown_request");
    assert_eq!(app.get_request(&id).await.unwrap_err().code, "not_found");
    assert!(agent.host.log().contains("action=asker.send stage=ended result=withdrawn"));
    agent.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e24_plan_mode_refuses_a_change_when_asked_and_when_started() {
    let agent = agent().await;
    let records = Arc::clone(&agent.host.core.transcripts);
    let mode = |mode: &'static str| {
        let records = Arc::clone(&records);
        async move {
            let revision = records.records().snapshot(SESSION).await.unwrap().policy_revision;
            records.records().update_policy(SESSION, revision, mode).await.unwrap();
        }
    };
    mode("plan").await;
    let answer = agent.answer(ASK).await;
    assert_eq!(answer["code"], "plan_mode");
    assert!(agent.waiting().is_empty());
    mode("ask").await;
    // The tool itself asks for no approval: the one entry is the action's.
    let (id, later) = agent.ask().await;
    assert_eq!(agent.waiting().len(), 1);
    mode("plan").await;
    assert_eq!(agent.start(&id, "marked-note").await.err(), Some(fugue_platform::errcode::Code::PermissionDenied));
    assert_eq!((agent.state(&id).await["state"].as_str(), agent.waiting().len()), (Some("waiting"), 1));
    drop(later);
    agent.host.stop().await;
}
