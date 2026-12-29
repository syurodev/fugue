//! The control data stored with events and transcript items, written byte for byte as Go's
//! `encoding/json` writes it.
//!
//! The metadata is an allowlist of enums, counts, identifiers and times (INV-09). Free text, such
//! as a title, a path or a command line, belongs in a sealed payload.

use std::fmt::Write;

use fugue_platform::errcode::Error;
use serde::Deserialize;

use crate::error::unavailable;

/// The control fields of a transcript item.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ItemMetadata {
    pub origin: String,
    pub model: String,
    pub reasoning_state: String,
    pub tool: String,
    pub status: String,
    pub exit_code: Option<i64>,
    pub duration_millis: i64,
    pub worker_id: String,
    pub background: bool,
    pub change_kind: String,
    pub lines_added: i64,
    pub lines_removed: i64,
    pub request_kind: String,
    pub decision: String,
    pub decider: String,
    pub receipt: String,
    pub step_count: i64,
    pub current_step: i64,
    pub source: String,
    pub proposal_id: String,
    pub agent_count: i64,
    pub task_id: String,
    pub resumes: String,
    /// The call a subagent sent its report by as a message; the Rust host alone writes it.
    pub report_sent: String,
    pub agent: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_tokens: i64,
    pub cost: f64,
    pub account: String,
    pub window: String,
    pub used: f64,
    pub reset_at: String,
    pub level: String,
    pub code: String,
    pub finding_count: i64,
    pub finding_files: i64,
    pub scan_incomplete: bool,
    pub files_added: i64,
    pub files_modified: i64,
    pub files_deleted: i64,
    pub files_renamed: i64,
    pub overlapped: bool,
    pub content_truncated: bool,
    pub raw_truncated: bool,
    pub original_content_bytes: i64,
    pub original_raw_bytes: i64,
}

/// One field's value, as far as writing and the allowlist care.
pub(crate) enum Value<'a> {
    Text(&'a str),
    Int(i64),
    MaybeInt(Option<i64>),
    Flag(bool),
    Number(f64),
}

impl Value<'_> {
    /// Go's zero value: left out of the JSON, and allowed on every kind.
    pub(crate) fn is_zero(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Int(number) => *number == 0,
            Self::MaybeInt(number) => number.is_none(),
            Self::Flag(set) => !set,
            Self::Number(number) => *number == 0.0,
        }
    }
}

macro_rules! fields {
    ($self:ident, $($kind:ident $name:ident),* $(,)?) => {
        [$((stringify!($name), fields!(@value $kind $self.$name))),*]
    };
    (@value Text $value:expr) => { Value::Text(&$value) };
    (@value $kind:ident $value:expr) => { Value::$kind($value) };
}

impl ItemMetadata {
    /// Every field under its JSON name, in the order Go declares and writes them.
    pub(crate) fn fields(&self) -> impl Iterator<Item = (&'static str, Value<'_>)> {
        fields!(self,
            Text origin, Text model, Text reasoning_state, Text tool, Text status, MaybeInt exit_code,
            Int duration_millis, Text worker_id, Flag background, Text change_kind, Int lines_added,
            Int lines_removed, Text request_kind, Text decision, Text decider, Text receipt, Int step_count,
            Int current_step, Text source, Text proposal_id, Int agent_count, Text task_id, Text resumes,
            Text report_sent,
            Text agent, Int input_tokens, Int output_tokens, Int cache_tokens, Number cost, Text account,
            Text window, Number used, Text reset_at, Text level, Text code, Int finding_count,
            Int finding_files, Flag scan_incomplete, Int files_added, Int files_modified, Int files_deleted,
            Int files_renamed, Flag overlapped, Flag content_truncated, Flag raw_truncated,
            Int original_content_bytes, Int original_raw_bytes,
        )
        .into_iter()
    }

    /// The stored JSON: zero fields left out. A number JSON cannot hold is refused.
    pub fn to_json(&self) -> Result<String, Error> {
        let mut object = Object::new();
        for (name, value) in self.fields().filter(|(_, value)| !value.is_zero()) {
            match value {
                Value::Text(text) => object.text(name, text)?,
                Value::Int(number) | Value::MaybeInt(Some(number)) => object.raw(name, &number.to_string()),
                Value::MaybeInt(None) => {}
                Value::Flag(set) => object.raw(name, if set { "true" } else { "false" }),
                Value::Number(number) => object.raw(name, &go_float(number)?),
            }
        }
        Ok(object.end())
    }
}

/// The allowlisted control data persisted with each event.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct EventMetadata {
    #[serde(rename = "ContentID")]
    pub content_id: String,
    #[serde(rename = "RawID")]
    pub raw_id: String,
    #[serde(rename = "ItemID")]
    pub item_id: String,
    pub state: String,
    pub waiting_reason: String,
    #[serde(rename = "TurnID")]
    pub turn_id: String,
    pub turn_origin: String,
    pub outcome: String,
    pub failure_code: String,
    pub stop_proof: String,
    pub item_kind: String,
    #[serde(rename = "ItemTurnID")]
    pub item_turn_id: String,
    pub item_revision: i64,
    pub item_metadata: Option<ItemMetadata>,
}

impl EventMetadata {
    pub fn to_json(&self) -> Result<String, Error> {
        let mut object = Object::new();
        for (name, value) in [
            ("ContentID", &self.content_id),
            ("RawID", &self.raw_id),
            ("ItemID", &self.item_id),
            ("State", &self.state),
            ("WaitingReason", &self.waiting_reason),
            ("TurnID", &self.turn_id),
            ("TurnOrigin", &self.turn_origin),
            ("Outcome", &self.outcome),
            ("FailureCode", &self.failure_code),
            ("StopProof", &self.stop_proof),
            ("ItemKind", &self.item_kind),
            ("ItemTurnID", &self.item_turn_id),
        ] {
            object.text(name, value)?;
        }
        object.raw("ItemRevision", &self.item_revision.to_string());
        match &self.item_metadata {
            Some(metadata) => object.raw("ItemMetadata", &metadata.to_json()?),
            None => object.raw("ItemMetadata", "null"),
        }
        Ok(object.end())
    }
}

/// A JSON object written field by field. Names are literals that need no escaping.
struct Object(String);

impl Object {
    fn new() -> Self {
        Self("{".to_owned())
    }

    fn raw(&mut self, name: &str, value: &str) {
        let comma = if self.0.len() > 1 { "," } else { "" };
        // Writing to a String cannot fail.
        let _ = write!(self.0, "{comma}\"{name}\":{value}");
    }

    fn text(&mut self, name: &str, value: &str) -> Result<(), Error> {
        self.raw(name, &go_string(value)?);
        Ok(())
    }

    fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// A string as Go writes it: `serde_json`'s escapes, plus those Go adds for HTML. The added
/// characters never occur inside an escape `serde_json` wrote.
fn go_string(text: &str) -> Result<String, Error> {
    let mut out = serde_json::to_string(text).map_err(unavailable)?;
    if out.contains(['<', '>', '&', '\u{2028}', '\u{2029}']) {
        out = out
            .replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
    }
    Ok(out)
}

/// A number as Go writes it: plain between 1e-6 and 1e21, else with a signed exponent.
pub(crate) fn go_float(number: f64) -> Result<String, Error> {
    if !number.is_finite() {
        return Err(unavailable("a metadata number is not finite"));
    }
    let size = number.abs();
    if size == 0.0 || (1e-6..1e21).contains(&size) {
        return Ok(number.to_string());
    }
    let text = format!("{number:e}");
    Ok(match text.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') => format!("{mantissa}e+{exponent}"),
        _ => text,
    })
}
