//! The tools that open a screen of the app, fill its form and, in `ui_request.rs`, ask the user to
//! run an action. The rules are at the head of `fugue-uiactions`; here are the arguments, the
//! answers and the words an agent reads.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use fugue_uiactions::{
    Action, Draft, Entry, Field, Kind, ModuleScreens, Refusal, Role, Screen, Status, Target, Value, Verb, MAX_LIST_BYTES, WAIT_LIFETIME,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde_json::{json, Map, Value as Json};
use tokio_util::sync::CancellationToken;

use super::group::{Outcome, Tool, ToolGroup};
use super::tokens::SessionBinding;
use super::ui_request::{REQUEST, REQUEST_DESCRIPTION, REQUEST_SCHEMA};
use crate::services::ui::UiHost;
use crate::services::vendor::USER_SESSION_ROLE;

const LIST: &str = "fugue_ui_list_screens";
const OPEN: &str = "fugue_ui_open";
const PREFILL: &str = "fugue_ui_prefill";
const ARGUMENTS_MAX_BYTES: usize = 32 << 10;
/// The room of a listing for the ids it left out.
const OMITTED_MAX_BYTES: usize = 4 << 10;
/// A draft holds long text, which JSON may write several times over.
pub(super) const PREFILL_MAX_BYTES: usize = 256 << 10;

const LIST_DESCRIPTION: &str = "Lists the screens of the app that you can open and fill. Call it first. Without a module it gives \
    each module with its screens and the ids of its actions; with a module it gives their targets, views, fields and the actions \
    the user may be asked to run.";
const OPEN_DESCRIPTION: &str = "Asks the app to show a screen to the user: a new form without a target, else the item the target \
    names. Some tools keep what they produced for the app and answer a result_id: give it with the screen they name, without a \
    target or a view, to show that data. A result that is unknown was dropped: run that tool again only if that changes nothing, \
    else ask the user.";
const PREFILL_DESCRIPTION: &str = "Asks the app to show a screen with your values in its form. Name the target to change a saved \
    item. One bad field refuses the whole draft.";
const GUIDANCE: &str = " The user reads, completes and saves it: you cannot save, delete or run anything. An answer of delivered \
    does not mean the user has seen or accepted it.";
const NO_SECRET: &str = " Never send a password or any other secret: the user types it, or you give the name of a stored one where \
    a field takes that.";

const LIST_SCHEMA: &str = r#"{"type":"object","properties":{"module":{"type":"string"}},"additionalProperties":false}"#;
const OPEN_SCHEMA: &str = r#"{"type":"object","properties":{"screen":{"type":"string"},
"target":{"type":"object","additionalProperties":{"type":"string"}},"view":{"type":"string"},"result_id":{"type":"string"}},
"required":["screen"],"additionalProperties":false}"#;
const PREFILL_SCHEMA: &str = r#"{"type":"object","properties":{"screen":{"type":"string"},
"target":{"type":"object","additionalProperties":{"type":"string"}},
"draft":{"type":"object","additionalProperties":{"type":["string","integer","boolean","array"]}}},
"required":["screen","draft"],"additionalProperties":false}"#;

pub(super) const BAD_ARGUMENTS: &str = "The arguments do not fit the input schema of the tool. Correct them.";

pub(crate) struct UiTools {
    pub(crate) ui: Arc<UiHost>,
    /// How long one call waits for the end of a request.
    pub(crate) wait: Duration,
}

impl UiTools {
    pub(super) fn new(ui: Arc<UiHost>) -> Self {
        Self { ui, wait: WAIT_LIFETIME }
    }
}

impl ToolGroup for UiTools {
    fn tools(&self) -> Vec<Tool> {
        let tool = |name, description: String, input_schema| Tool { name, description, input_schema };
        vec![
            tool(LIST, LIST_DESCRIPTION.to_owned(), LIST_SCHEMA),
            tool(OPEN, format!("{OPEN_DESCRIPTION}{GUIDANCE}{NO_SECRET}"), OPEN_SCHEMA),
            tool(PREFILL, format!("{PREFILL_DESCRIPTION}{GUIDANCE}{NO_SECRET}"), PREFILL_SCHEMA),
            tool(REQUEST, format!("{REQUEST_DESCRIPTION}{NO_SECRET}"), REQUEST_SCHEMA),
        ]
    }

    /// For a session the user opened alone: one that another session started opens nothing.
    fn available(&self, role: &str) -> bool {
        role == USER_SESSION_ROLE
    }

    fn arguments_limit(&self, tool: &str) -> usize {
        match tool {
            PREFILL | REQUEST => PREFILL_MAX_BYTES,
            _ => ARGUMENTS_MAX_BYTES,
        }
    }

    fn call<'a>(
        &'a self,
        caller: &'a SessionBinding,
        tool: &'static str,
        arguments: Vec<u8>,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        async move {
            match tool {
                LIST => self.list(&arguments),
                OPEN => self.open(&caller.session_id, &arguments).await,
                REQUEST => self.request(&caller.session_id, &arguments).await,
                _ => self.prefill(&caller.session_id, &arguments).await,
            }
        }
        .boxed()
    }
}

impl UiTools {
    fn list(&self, arguments: &[u8]) -> Outcome {
        let module = match object(arguments, &["module"]).map(|mut fields| fields.remove("module")) {
            Some(None) => None,
            Some(Some(Json::String(module))) => Some(module),
            _ => return failure("invalid_value", BAD_ARGUMENTS),
        };
        match self.ui.service.list(module.as_deref()) {
            Ok(modules) if module.is_none() => bounded("modules", modules.iter().map(|listed| (listed.module, summary(listed)))),
            Ok(modules) => {
                let screens = modules.iter().flat_map(|listed| listed.screens.iter().map(|screen| (screen, &listed.actions)));
                bounded("screens", screens.map(|(screen, actions)| (screen.id, detail(screen, actions))))
            }
            Err(refusal) => refused(refusal),
        }
    }

    async fn open(&self, session: &str, arguments: &[u8]) -> Outcome {
        let service = &self.ui.service;
        let Some(asked) = Asked::read(arguments, &["screen", "target", "view", "result_id"]) else {
            return malformed(service.malformed(session, Verb::Open).await);
        };
        let reply = match &asked.result_id {
            Some(id) => service.open_result(session, &asked.name, id).await,
            None => service.open(session, &asked.name, asked.target, asked.view.as_deref()).await,
        };
        replied(reply)
    }

    async fn prefill(&self, session: &str, arguments: &[u8]) -> Outcome {
        let service = &self.ui.service;
        let asked = Asked::read(arguments, &["screen", "target", "draft"]);
        let Some(Asked { name: screen, target, draft: Some(draft), .. }) = asked else {
            return malformed(service.malformed(session, Verb::Prefill).await);
        };
        replied(service.prefill(session, &screen, target, draft).await)
    }
}

/// The arguments that name a screen or an action and what to put on it.
pub(super) struct Asked {
    /// The screen, or the action: the argument `known` starts with.
    pub(super) name: String,
    pub(super) target: Target,
    view: Option<String>,
    pub(super) draft: Option<Draft>,
    /// Never with a target or a view: a result keeps its own.
    result_id: Option<String>,
}

impl Asked {
    /// `None` for anything but the arguments `known`, each of its own shape.
    pub(super) fn read(arguments: &[u8], known: &[&str]) -> Option<Self> {
        let mut fields = object(arguments, known)?;
        let Some(Json::String(name)) = fields.remove(*known.first()?) else { return None };
        let target = match fields.remove("target") {
            None => Target::default(),
            Some(Json::Object(keys)) => {
                let text = |(key, value)| match value {
                    Json::String(value) => Some((key, value)),
                    _ => None,
                };
                Target::from(keys.into_iter().map(text).collect::<Option<BTreeMap<_, _>>>()?)
            }
            Some(_) => return None,
        };
        let view = match fields.remove("view") {
            None => None,
            Some(Json::String(view)) => Some(view),
            Some(_) => return None,
        };
        let draft = match fields.remove("draft") {
            None => None,
            Some(Json::Object(values)) => Some(values.into_iter().map(|(name, sent)| (name, value(sent))).collect()),
            Some(_) => return None,
        };
        let result_id = match fields.remove("result_id") {
            None => None,
            Some(Json::String(id)) if target.is_empty() && view.is_none() => Some(id),
            Some(_) => return None,
        };
        Some(Self { name, target, view, draft, result_id })
    }
}

/// The arguments as an object with no key but `known`. The parse error is dropped: it may quote
/// the arguments.
pub(super) fn object(arguments: &[u8], known: &[&str]) -> Option<Map<String, Json>> {
    let arguments: &[u8] = if arguments.is_empty() { b"{}" } else { arguments };
    match serde_json::from_slice(arguments) {
        Ok(Json::Object(fields)) if fields.keys().all(|key| known.contains(&key.as_str())) => Some(fields),
        _ => None,
    }
}

/// A draft value: a scalar, or the entries of a list, whose attributes are scalars.
fn value(sent: Json) -> Value {
    let entry = |sent| match sent {
        Json::Object(attributes) => Some(attributes.into_iter().map(|(name, sent)| (name, scalar(sent))).collect::<Entry>()),
        _ => None,
    };
    match sent {
        Json::Array(entries) => entries.into_iter().map(entry).collect::<Option<Vec<_>>>().map_or(Value::Other, Value::List),
        other => scalar(other),
    }
}

fn scalar(sent: Json) -> Value {
    match sent {
        Json::String(text) => Value::Text(text),
        Json::Number(number) => number.as_i64().map_or(Value::Other, Value::Int),
        Json::Bool(value) => Value::Bool(value),
        _ => Value::Other,
    }
}

pub(super) fn answered(body: &Json, is_error: bool) -> Outcome {
    Outcome { text: body.to_string(), is_error, later: None, sent: None }
}

pub(super) fn failure(code: &str, next: &str) -> Outcome {
    answered(&json!({"code": code, "next": next}), true)
}

/// Arguments that did not parse were counted; only the limit changes the answer.
pub(super) fn malformed(refusal: Refusal) -> Outcome {
    match refusal {
        Refusal::Rule { code: fugue_uiactions::Code::InvalidValue, .. } => failure("invalid_value", BAD_ARGUMENTS),
        other => refused(other),
    }
}

fn replied(reply: Result<Status, Refusal>) -> Outcome {
    let status = match reply {
        Ok(status) => status,
        Err(refusal) => return refused(refusal),
    };
    let next = match status {
        Status::Delivered => "Delivered to the app. The user has not necessarily seen or accepted it: they check, complete and save it.",
        Status::NoWindow => "No app window of this workspace is open, and nothing was kept. Ask the user to open the app.",
        Status::NotSupported => "The open app window cannot show this screen. Tell the user what to enter instead.",
        Status::Declined => "The user declined an earlier draft for this screen and target. Do not send another for ten minutes.",
    };
    answered(&json!({"status": status.as_str(), "next": next}), false)
}

pub(super) fn refused(refusal: Refusal) -> Outcome {
    use fugue_uiactions::Code;
    let Refusal::Rule { code, field, retry_after } = refusal else {
        return failure("failed", "The request could not be made. Try again later, or tell the user what to enter.");
    };
    let next = match code {
        Code::UnknownModule => "Call fugue_ui_list_screens without a module to see the modules.",
        Code::UnknownScreen => "Use a screen id from fugue_ui_list_screens.",
        Code::UnknownView => "Use a view the screen lists, or none.",
        Code::InvalidTarget => "Give every target key the screen lists, as plain text, or no target for a new form. A view needs one.",
        Code::TargetNotVisible => "No such item is seen from this workspace. Check the target.",
        Code::UnknownField => "Use only the fields the screen lists.",
        Code::UserOnlyField => "Only the user fills this field. Leave it out and ask them to fill it.",
        Code::SecretField => "Never send a secret. Leave the field out: the user types it.",
        Code::InvalidValue if field.is_empty() => "The fields do not fit together. Correct them and send the whole draft again.",
        Code::InvalidValue => "Correct the named field and send the whole draft again.",
        Code::TooLarge => "Send less.",
        Code::RateLimited => "Wait retry_after_seconds before the next request.",
        Code::VaultLocked => "The vault is locked. Ask the user to unlock it.",
        Code::UnknownResult => {
            "No result of this id for this screen: dropped, or never made. Run its tool again only if that changes nothing, else ask the user."
        }
        Code::UnknownAction => "Use an action id from fugue_ui_list_screens.",
        Code::AlreadyWaiting => "An action you asked for still waits for the user. Send that same call again to wait for it.",
        Code::PlanMode => "The session is in Plan mode, where nothing may change. Tell the user what you would run.",
        Code::DeclinedRecently => "The user declined a draft for this screen and target. Do not ask again for ten minutes.",
    };
    let mut body = json!({"code": code.as_str(), "next": next});
    if !field.is_empty() {
        body["field"] = field.into();
    }
    if code == Code::RateLimited {
        body["retry_after_seconds"] = retry_after.as_secs().into();
    }
    answered(&body, true)
}

/// As many of `items` as one answer holds, and the ids of those left out.
fn bounded(name: &str, items: impl Iterator<Item = (&'static str, Json)>) -> Outcome {
    let items: Vec<(&str, usize, Json)> = items.map(|(id, item)| (id, item.to_string().len() + 1, item)).collect();
    // The room of the answer around the items.
    let (mut size, mut left) = (64, 0);
    let whole = size + items.iter().map(|(_, length, _)| length).sum::<usize>() <= MAX_LIST_BYTES;
    // Ids need room only when something is left out.
    let room = if whole { MAX_LIST_BYTES } else { MAX_LIST_BYTES - OMITTED_MAX_BYTES };
    let (mut kept, mut omitted) = (Vec::new(), Vec::new());
    for (id, length, item) in items {
        if size + length <= room {
            size += length;
            kept.push(item);
        } else if left + id.len() + 3 <= OMITTED_MAX_BYTES {
            left += id.len() + 3;
            omitted.push(id);
        }
    }
    let mut body = json!({name: kept});
    if !omitted.is_empty() {
        body["omitted"] = omitted.into();
    }
    answered(&body, false)
}

fn summary(listed: &ModuleScreens) -> Json {
    let screens: Vec<Json> = listed.screens.iter().map(|screen| json!({"screen": screen.id, "title": screen.title})).collect();
    let actions: Vec<&str> = listed.actions.iter().map(|action| action.id).collect();
    json!({"module": listed.module, "screens": screens, "actions": actions})
}

fn detail(screen: &Screen, actions: &[Arc<Action>]) -> Json {
    let target: Vec<Json> = screen.target.iter().map(|key| json!({"key": key.name, "max_bytes": key.max_bytes})).collect();
    let fields: Vec<Json> = screen.fields.iter().map(described).collect();
    let actions: Vec<Json> = actions.iter().filter(|action| action.screen == screen.id).map(|action| offered(action)).collect();
    json!({
        "screen": screen.id,
        "title": screen.title,
        "target": target,
        "views": screen.views,
        "fields": fields,
        "user_only": screen.user_only,
        "needs_vault": screen.needs_vault,
        "actions": actions,
    })
}

/// An action, with what its outcome may tell.
fn offered(action: &Action) -> Json {
    let fields: Vec<&str> = action.fields.iter().map(|(name, _)| *name).collect();
    json!({"action": action.id, "label": action.label, "counts": action.counts, "result_fields": fields})
}

fn described(field: &Field) -> Json {
    let mut body = json!({"name": field.name, "label": field.label, "max_bytes": field.max_bytes});
    body["kind"] = match &field.kind {
        Kind::Text => "text",
        Kind::HostName => "host_name",
        Kind::Int { min, max } => {
            body["min"] = (*min).into();
            body["max"] = (*max).into();
            "int"
        }
        Kind::Enum(values) => {
            body["values"] = json!(values);
            "enum"
        }
        Kind::Bool => "bool",
        Kind::Path => "path",
        Kind::Ref => "name_of_an_item",
        Kind::Multiline { syntax } => {
            body["syntax"] = (*syntax).into();
            "multiline"
        }
        Kind::List(attributes) => {
            body["attributes"] = attributes.iter().map(described).collect();
            "list"
        }
        Kind::SecretRef => "name_of_a_stored_secret",
    }
    .into();
    if field.role != Role::None {
        body["role"] = match field.role {
            Role::TrustAnchor => "trust_anchor",
            _ => "endpoint",
        }
        .into();
    }
    body
}
