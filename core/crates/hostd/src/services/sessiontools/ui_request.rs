//! `fugue_ui_request`: ask the user to run an action, wait for the end, and read how a request
//! stands. The call runs nothing.

use std::sync::Arc;

use fugue_uiactions::{RequestState, Verb};
use futures::FutureExt;
use serde_json::Value as Json;

use super::group::{Later, Outcome};
use super::ui_tools::{answered, failure, malformed, object, refused, Asked, UiTools, BAD_ARGUMENTS};

pub(super) const REQUEST: &str = "fugue_ui_request";

pub(super) const REQUEST_DESCRIPTION: &str = "Asks the user to run an action the app lists on a screen: you name the action, the item \
    and what its form holds. The user sees it, may change it, and starts it or declines: you cannot run it. The call waits for the \
    outcome, up to 30 minutes. If the call is cut, send the very same one again: it joins what you asked and does not ask twice. \
    With request_id alone it answers at once how that request stands.";

pub(super) const REQUEST_SCHEMA: &str = r#"{"type":"object","properties":{"action":{"type":"string"},
"target":{"type":"object","additionalProperties":{"type":"string"}},
"draft":{"type":"object","additionalProperties":{"type":["string","integer","boolean","array"]}},
"request_id":{"type":"string"}},"additionalProperties":false}"#;

const UNKNOWN: &str = "No request of this session has this id: it may be dropped, or from before the app restarted. This does NOT mean \
    the action did not run. Check for yourself or ask the user before you ask for it again.";

impl UiTools {
    pub(super) async fn request(&self, session: &str, arguments: &[u8]) -> Outcome {
        let known = ["action", "target", "draft", "request_id"];
        if let Some(mut fields) = object(arguments, &known).filter(|fields| fields.contains_key("request_id")) {
            return match (fields.remove("request_id"), fields.is_empty()) {
                (Some(Json::String(id)), true) => self.read(session, &id).await,
                _ => failure("invalid_value", BAD_ARGUMENTS),
            };
        }
        let Some(asked) = Asked::read(arguments, &known[..3]) else {
            return malformed(self.ui.service.malformed(session, Verb::Request).await);
        };
        let draft = asked.draft.unwrap_or_default();
        let id = match self.ui.service.request(session, &asked.name, asked.target, draft).await {
            Ok(id) => id,
            Err(refusal) => return refused(refusal),
        };
        let (wait, limit) = (self.ui.service.wait(&id), self.wait);
        // Whether it ended or the time ran out, the answer is how it stands.
        let ready = async move { drop(tokio::time::timeout(limit, wait).await) }.boxed();
        let arguments = serde_json::json!({ "request_id": id }).to_string().into_bytes();
        Outcome { text: String::new(), is_error: false, later: Some(Later { ready, arguments }), sent: None }
    }

    async fn read(&self, session: &str, id: &str) -> Outcome {
        let Some(mut report) = self.ui.service.report(session, id).await else {
            return failure("unknown_request", UNKNOWN);
        };
        report.body.insert("next".to_owned(), next(report.state).into());
        let outcome = answered(&Json::Object(report.body), false);
        // The end counts as heard once the call is answered, not when it was read.
        let ui = Arc::clone(&self.ui);
        let sent = report.heard.map(|end| Box::new(move || ui.service.heard(end)) as Box<dyn FnOnce() + Send>);
        Outcome { sent, ..outcome }
    }
}

/// What the agent does with a request at this state.
fn next(state: RequestState) -> &'static str {
    match state {
        RequestState::Waiting => {
            "The user has not started it yet. Do not poll: to wait, send the very same call again, with action, target and draft. \
             It waits and does not ask twice."
        }
        RequestState::Running => "It still runs. Do not poll: send the very same call again to wait for it. It does not run twice.",
        RequestState::Done => "It ran. outcome says how it went, edited what the user changed before starting it.",
        RequestState::Declined => "The user declined, so nothing ran. Do not ask again unless the user asks for it.",
        RequestState::Expired => "The user did not start it in time, so nothing ran. Ask the user before you ask again.",
        RequestState::Withdrawn => "It was taken back before it started, so nothing ran.",
        RequestState::OutcomeUnknown => {
            "Whether it ran, and how far, is unknown. Never run it again without asking the user: it could happen twice."
        }
    }
}
