//! A workspace's merged configuration as rows, ported from `effectiveRows` in
//! `desktop/src/renderer/modules/settings/settingsModel.ts`: the host's tree flattened to dotted keys, each with
//! the tier it came from. The host's answer is untrusted, so the rows, the depth and each text are bounded.
//! The values are configuration the user did not ask to have logged: nothing here prints one.

use std::collections::{BTreeMap, HashMap};

use prost_types::value::Kind;
use prost_types::{Struct, Value as PbValue};
use serde_json::Value;

use super::redacted::redacted_debug;

const MAX_ROWS: usize = 4096;
const MAX_DEPTH: usize = 32;
const MAX_KEY_BYTES: usize = 512;
const MAX_VALUE_BYTES: usize = 1024;

/// The tier a value was resolved from, as the host numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Default,
    Global,
    Workspace,
    Session,
    Unknown,
}

impl Tier {
    fn of(number: Option<i64>) -> Self {
        match number {
            Some(1) => Self::Default,
            Some(2) => Self::Global,
            Some(3) => Self::Workspace,
            Some(4) => Self::Session,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Global => "Global",
            Self::Workspace => "Workspace",
            Self::Session => "Session",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct EffectiveRow {
    pub key: String,
    /// The value as JSON text, clipped.
    pub value: String,
    pub tier: Tier,
}

redacted_debug!(EffectiveRow, "EffectiveRow", key, tier);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct EffectiveConfig {
    /// In key order.
    pub rows: Vec<EffectiveRow>,
    /// The host sent more than the bounds allow; the rows are the first ones.
    pub truncated: bool,
}

redacted_debug!(EffectiveConfig, "EffectiveConfig", truncated);

impl EffectiveConfig {
    pub fn from_pb(values: Option<Struct>, provenance: &HashMap<String, i64>) -> Self {
        let mut out = Self::default();
        if let Some(values) = values {
            flatten("", &values.fields, 0, provenance, &mut out);
        }
        out.rows.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }
}

fn flatten(prefix: &str, fields: &BTreeMap<String, PbValue>, depth: usize, provenance: &HashMap<String, i64>, out: &mut EffectiveConfig) {
    for (name, value) in fields {
        if out.rows.len() >= MAX_ROWS {
            out.truncated = true;
            return;
        }
        let key = if prefix.is_empty() { name.clone() } else { format!("{prefix}.{name}") };
        match &value.kind {
            Some(Kind::StructValue(inner)) if depth < MAX_DEPTH => flatten(&key, &inner.fields, depth + 1, provenance, out),
            _ => {
                let tier = Tier::of(provenance.get(&key).copied());
                let text = serde_json::to_string(&to_json(value, 0, &mut out.truncated)).unwrap_or_default();
                out.rows.push(EffectiveRow { key: clip(key, MAX_KEY_BYTES), value: clip(text, MAX_VALUE_BYTES), tier });
            }
        }
    }
}

fn to_json(value: &PbValue, depth: usize, truncated: &mut bool) -> Value {
    if depth > MAX_DEPTH {
        *truncated = true;
        return Value::Null;
    }
    match &value.kind {
        None | Some(Kind::NullValue(_)) => Value::Null,
        Some(Kind::BoolValue(b)) => Value::Bool(*b),
        Some(Kind::StringValue(s)) => Value::String(s.clone()),
        // A whole number prints as one, the way JavaScript prints it; NaN and infinity have no JSON form.
        Some(Kind::NumberValue(n)) if n.fract() == 0.0 && n.abs() < 9.0e15 => Value::from(*n as i64),
        Some(Kind::NumberValue(n)) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        Some(Kind::ListValue(list)) => Value::Array(list.values.iter().map(|v| to_json(v, depth + 1, truncated)).collect()),
        Some(Kind::StructValue(s)) => Value::Object(s.fields.iter().map(|(k, v)| (k.clone(), to_json(v, depth + 1, truncated))).collect()),
    }
}

/// Cuts `text` to at most `max` bytes on a character boundary, marking the cut.
fn clip(mut text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut end = max.saturating_sub(3);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("...");
    text
}

#[cfg(test)]
#[path = "effective_config_tests.rs"]
mod tests;
