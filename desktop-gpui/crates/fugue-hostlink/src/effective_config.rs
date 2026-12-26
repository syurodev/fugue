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
    fn of(number: i64) -> Self {
        match number {
            1 => Self::Default,
            2 => Self::Global,
            3 => Self::Workspace,
            4 => Self::Session,
            _ => Self::Unknown,
        }
    }

    /// The tier the host names for `path`. The host names one source for all of `host.extra_accounts`, which stands for
    /// each vendor in it; no other key stands for another. A value the host names no source for reads "Unknown".
    fn at(path: &str, provenance: &HashMap<String, i64>) -> Self {
        let whole = || path.starts_with("host.extra_accounts.").then(|| provenance.get("host.extra_accounts")).flatten();
        provenance.get(path).or_else(whole).map_or(Self::Unknown, |&number| Self::of(number))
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
            flatten(("", ""), &values.fields, 0, provenance, &mut out);
        }
        out.rows.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }
}

/// The values name each setting by the field of the host's struct (`Host.MaxSessions`), the provenance by the key a file
/// writes it under (`host.max_sessions`): `prefix` carries both.
fn flatten(
    prefix: (&str, &str),
    fields: &BTreeMap<String, PbValue>,
    depth: usize,
    provenance: &HashMap<String, i64>,
    out: &mut EffectiveConfig,
) {
    for (name, value) in fields {
        if out.rows.len() >= MAX_ROWS {
            out.truncated = true;
            return;
        }
        let key = dotted(prefix.0, name);
        // The names under `profiles` are the user's own, not fields of the host.
        let path = if prefix.1 == "profiles" { dotted(prefix.1, name) } else { dotted(prefix.1, &snake(name)) };
        match &value.kind {
            Some(Kind::StructValue(inner)) if depth < MAX_DEPTH => flatten((&key, &path), &inner.fields, depth + 1, provenance, out),
            // What the host's merge leaves over: always null, and no setting of its own.
            None | Some(Kind::NullValue(_)) if matches!(path.as_str(), "env.keep_add" | "env.override_allow_add") => {}
            _ => {
                let tier = Tier::at(&path, provenance);
                let text = serde_json::to_string(&to_json(value, 0, &mut out.truncated)).unwrap_or_default();
                out.rows.push(EffectiveRow { key: clip(key, MAX_KEY_BYTES), value: clip(text, MAX_VALUE_BYTES), tier });
            }
        }
    }
}

fn dotted(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

/// `MaxSessions` as `max_sessions`, `MineJQL` as `mine_jql`, `MCPTools` as `mcp_tools`.
fn snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut before: Option<char> = None;
    let mut rest = name.chars().peekable();
    while let Some(c) = rest.next() {
        let starts_word =
            c.is_ascii_uppercase() && before.is_some_and(|b| !b.is_ascii_uppercase() || rest.peek().is_some_and(char::is_ascii_lowercase));
        if starts_word {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
        before = Some(c);
    }
    out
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
