//! What a card shows of a write, and which values neither the card nor the store may get.

use fugue_memory::Entry;
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Map, Value};

/// The arguments the store takes for `op`, in the order a card shows them. It ignores the others,
/// which the card therefore leaves out: what it shows is what gets written.
fn written_by(op: &str) -> &'static [&'static str] {
    match op {
        "add" => &["kind", "label", "summary", "keywords", "anchors", "body"],
        "update" => &["id", "revision", "kind", "label", "summary", "keywords", "anchors", "body"],
        _ => &["id", "revision", "reason", "superseded_by"],
    }
}

/// What an update replaces whether it is sent or not.
const REPLACED: [&str; 3] = ["keywords", "anchors", "body"];

/// A file of an entry, without the hash the store keeps of it.
#[derive(serde::Serialize)]
pub(super) struct Anchored {
    pub(super) root_name: String,
    pub(super) rel_path: String,
}

/// The entry an update or invalidation changes, masked.
#[derive(serde::Serialize)]
pub(super) struct Current {
    pub(super) kind: &'static str,
    pub(super) label: String,
    pub(super) summary: String,
    pub(super) body: String,
    pub(super) keywords: Vec<String>,
    pub(super) anchors: Vec<Anchored>,
    pub(super) verified: bool,
    pub(super) validity: &'static str,
}

impl Current {
    /// Every text of `entry`, to be masked by the caller.
    pub(super) fn of(entry: Entry) -> Self {
        let anchors = entry.anchors.into_iter().map(|a| Anchored { root_name: a.root_name, rel_path: a.rel_path });
        Self {
            kind: entry.kind.as_str(),
            label: entry.label,
            summary: entry.summary,
            body: entry.body,
            keywords: entry.keywords,
            anchors: anchors.collect(),
            verified: entry.verified,
            validity: entry.validity.as_str(),
        }
    }

    fn holds(&self, field: &str) -> bool {
        match field {
            "keywords" => !self.keywords.is_empty(),
            "anchors" => !self.anchors.is_empty(),
            _ => !self.body.is_empty(),
        }
    }
}

/// What an update or an invalidation leaves an entry as, whatever it was.
#[derive(serde::Serialize)]
struct Becomes {
    verified: bool,
    validity: &'static str,
}

/// What the card shows of a write. A field given as `null` is one left out.
pub(super) struct Shown<'a> {
    pub(super) fields: &'a Map<String, Value>,
    pub(super) current: Option<Current>,
}

fn empty(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(text)) => text.is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        _ => true,
    }
}

impl Serialize for Shown<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        let given = |name: &str| self.fields.get(name).filter(|value| !value.is_null());
        let op = given("op").and_then(Value::as_str).unwrap_or_default();
        map.serialize_entry("op", op)?;
        let update = op == "update";
        if update {
            let held = |name: &&str| self.current.as_ref().is_some_and(|current| current.holds(name));
            let removed: Vec<&str> = REPLACED.into_iter().filter(|name| empty(given(name))).filter(held).collect();
            if !removed.is_empty() {
                map.serialize_entry("removed", &removed)?;
            }
        }
        let superseded = given("superseded_by").and_then(Value::as_str).is_some_and(|by| !by.trim().is_empty());
        let validity = match op {
            "update" => Some("valid"),
            "invalidate" if superseded => Some("superseded"),
            "invalidate" => Some("invalid"),
            _ => None,
        };
        if let Some(validity) = validity {
            map.serialize_entry("becomes", &Becomes { verified: false, validity })?;
        }
        for name in written_by(op) {
            match given(name) {
                Some(value) => map.serialize_entry(name, value)?,
                None if update && *name == "body" => map.serialize_entry(name, "")?,
                None if update && REPLACED.contains(name) => map.serialize_entry(name, &[(); 0])?,
                None => {}
            }
        }
        // Last: the longest part, and the one a short view may cut.
        if let Some(current) = &self.current {
            map.serialize_entry("current", current)?;
        }
        map.end()
    }
}

/// A character that shows as nothing, so that a value split by it reads whole.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// Every string inside `values`, and each that holds invisible characters once more without them.
pub(super) fn texts<'a>(values: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let mut found = Vec::new();
    let mut waiting: Vec<&Value> = values.collect();
    while let Some(value) = waiting.pop() {
        match value {
            Value::String(text) => {
                if text.contains(invisible) {
                    found.push(text.chars().filter(|c| !invisible(*c)).collect());
                }
                found.push(text.clone());
            }
            Value::Array(items) => waiting.extend(items),
            Value::Object(fields) => waiting.extend(fields.values()),
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
    found
}
