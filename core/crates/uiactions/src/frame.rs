//! What leaves for the agent: every text masked at this one exit, then the outcome and the edits
//! held to their sizes. Errors and totals survive the cut, and it says what it left out.

use serde_json::{json, Map, Value as Json};

use crate::action::Outcome;
use crate::edited::{Edit, Ran};
use crate::ports::Ports;
use crate::requests::Snapshot;
use crate::text::{cut, one_line};
use crate::value::Value;
use crate::{MAX_EDITED_BYTES, MAX_OUTCOME_BYTES, MAX_PROGRESS_BYTES};

/// The longest message or field of an outcome that does not fit whole.
const SHORT_BYTES: usize = 512;

/// The mask of one answer, and whether it ever failed.
struct Mask<'a> {
    ports: &'a dyn Ports,
    failed: bool,
}

impl Mask<'_> {
    /// `text` as the agent may read it; `None` when it cannot be masked, and then none of it leaves.
    async fn text(&mut self, text: &str) -> Option<String> {
        if text.is_empty() {
            return Some(String::new());
        }
        let masked = self.ports.mask(text).await.ok();
        self.failed |= masked.is_none();
        masked
    }

    /// A scalar of a draft. A list holds no list.
    async fn scalar(&mut self, value: &Value) -> Option<Json> {
        Some(match value {
            Value::Text(text) => self.text(text).await?.into(),
            Value::Int(number) => (*number).into(),
            Value::Bool(value) => (*value).into(),
            Value::List(_) | Value::Other => Json::Null,
        })
    }

    async fn value(&mut self, value: &Value) -> Option<Json> {
        let Value::List(entries) = value else { return self.scalar(value).await };
        let mut list = Vec::new();
        for entry in entries {
            let mut kept = Map::new();
            for (name, value) in entry {
                kept.insert(name.clone(), self.scalar(value).await?);
            }
            list.push(Json::Object(kept));
        }
        Some(list.into())
    }
}

/// The result, counts and error of an outcome or of one of its steps.
async fn step(mask: &mut Mask<'_>, outcome: &Outcome) -> Map<String, Json> {
    let mut body = Map::new();
    body.insert("result".into(), outcome.result.into());
    if !outcome.counts.is_empty() {
        let counts = outcome.counts.iter().map(|(name, number)| ((*name).to_string(), (*number).into()));
        body.insert("counts".into(), Json::Object(counts.collect()));
    }
    if let Some((code, message)) = &outcome.error {
        let message = mask.text(message).await.unwrap_or_default();
        body.insert("error".into(), json!({"code": code, "message": message}));
    }
    body
}

fn size(body: &Map<String, Json>) -> usize {
    serde_json::to_string(body).map_or(usize::MAX, |text| text.len())
}

/// True when it was cut.
fn shorten(text: &mut Json) -> bool {
    let Json::String(text) = text else { return false };
    let long = text.len() > SHORT_BYTES;
    cut(text, SHORT_BYTES);
    long
}

fn shorten_message(body: &mut Map<String, Json>) -> bool {
    body.get_mut("error").and_then(|error| error.get_mut("message")).is_some_and(shorten)
}

/// The outcome, and whether a text of it was cut.
async fn outcome(mask: &mut Mask<'_>, outcome: &Outcome) -> (Map<String, Json>, bool) {
    let mut body = step(mask, outcome).await;
    let mut fields = Map::new();
    for (name, value) in &outcome.fields {
        fields.insert((*name).to_string(), mask.text(value).await.unwrap_or_default().into());
    }
    if !fields.is_empty() {
        body.insert("fields".into(), Json::Object(fields));
    }
    let mut steps = Vec::new();
    for item in &outcome.items {
        steps.push(Some(step(mask, item).await));
    }
    let length = |step: &Option<Map<String, Json>>| step.as_ref().map_or(0, |step| size(step) + 1);
    // With room for the names around the steps.
    let room = MAX_OUTCOME_BYTES - 64;
    let mut short = false;
    // Every long text is cut before a step is given up.
    if size(&body) + steps.iter().map(length).sum::<usize>() > room {
        steps.iter_mut().flatten().for_each(|step| short |= shorten_message(step));
        short |= shorten_message(&mut body);
        if let Some(Json::Object(fields)) = body.get_mut("fields") {
            fields.values_mut().for_each(|field| short |= shorten(field));
        }
    }
    // Fields that alone take all the room go before a failed step does.
    if size(&body) > room {
        if let Some(Json::Object(fields)) = body.remove("fields") {
            body.insert("omitted_fields".into(), fields.len().into());
        }
    }
    let mut used = size(&body) + steps.iter().map(length).sum::<usize>();
    for at in outcome.given_up() {
        if used <= room {
            break;
        }
        used -= length(&steps[at]);
        steps[at] = None;
    }
    let all = outcome.items.len() + outcome.omitted;
    let items: Vec<Json> = steps.into_iter().flatten().map(Json::Object).collect();
    if all > items.len() {
        body.insert("omitted_items".into(), (all - items.len()).into());
    }
    if all > 0 {
        body.insert("items".into(), items.into());
    }
    (body, short)
}

/// The edits, and whether a value was cut or left out. Every name is listed: the room of all of
/// them is taken before the first value.
async fn edited(mask: &mut Mask<'_>, edits: &[Edit]) -> (Vec<Json>, bool) {
    let mut list: Vec<Json> = edits.iter().map(|edit| json!({"name": edit.name})).collect();
    let mut room = MAX_EDITED_BYTES.saturating_sub(Json::from(list.clone()).to_string().len());
    let mut truncated = false;
    for (edit, entry) in edits.iter().zip(&mut list) {
        let value = match &edit.ran {
            Ran::Value(value) => mask.value(value).await,
            Ran::Nothing => Some(Json::Null),
            Ran::Hidden => continue,
        };
        let Some(mut value) = value else {
            truncated = true;
            continue;
        };
        // What it takes in the entry: `,"value":` and the value.
        let length = |value: &Json| value.to_string().len() + 9;
        // A long text is halved until it fits; a long list goes, and its name stays.
        while length(&value) > room {
            truncated = true;
            match &mut value {
                Json::String(text) if !text.is_empty() => {
                    let half = text.len() / 2;
                    cut(text, half);
                }
                _ => break,
            }
        }
        if length(&value) <= room {
            room -= length(&value);
            entry["value"] = value;
        }
    }
    (list, truncated)
}

/// The record as one object, and whether every text of it could be masked.
pub(crate) async fn report(ports: &dyn Ports, id: &str, snapshot: &Snapshot) -> (Map<String, Json>, bool) {
    let mut mask = Mask { ports, failed: false };
    let mut body = Map::new();
    body.insert("request_id".into(), id.into());
    body.insert("state".into(), snapshot.state.as_str().into());
    // Masked whole, and only then made one line and cut: either could split a secret.
    if let Some(line) = mask.text(&snapshot.progress).await.filter(|line| !line.is_empty()) {
        body.insert("progress".into(), one_line(&line, MAX_PROGRESS_BYTES).into());
    }
    let mut truncated = false;
    if let Some(done) = &snapshot.outcome {
        let (done, short) = outcome(&mut mask, done).await;
        body.insert("outcome".into(), Json::Object(done));
        truncated = short;
    }
    if snapshot.state != crate::RequestState::Waiting {
        let (list, short) = edited(&mut mask, &snapshot.edited).await;
        body.insert("edited".into(), list.into());
        truncated |= short;
    }
    if truncated || mask.failed {
        body.insert("truncated".into(), true.into());
    }
    (body, !mask.failed)
}
