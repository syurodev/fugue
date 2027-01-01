//! What the user changed before they started a request, by name, with what ran (UIA-38).

use std::collections::BTreeSet;

use crate::ports::UiEvent;
use crate::screen::Screen;
use crate::value::{Draft, Saved, Target, Value};

/// One change.
#[derive(Clone)]
pub(crate) struct Edit {
    /// A field, or `target.<key>`.
    pub(crate) name: String,
    pub(crate) ran: Ran,
}

#[derive(Clone)]
pub(crate) enum Ran {
    Value(Value),
    /// The agent gave a value and none ran.
    Nothing,
    /// A field the user alone fills: its value is never the agent's to read.
    Hidden,
}

/// A field the agent did not send counts as changed against its saved value, and one that had
/// neither counts as changed: a default the user did not touch is not in `draft`.
pub(crate) fn edits(screen: &Screen, asked: &UiEvent, saved: &Saved, target: &Target, draft: &Draft, user_filled: &[&str]) -> Vec<Edit> {
    let mut edits = Vec::new();
    let keys: BTreeSet<&str> = asked.target.iter().chain(target.iter()).map(|(key, _)| key).collect();
    for key in keys {
        if asked.target.get(key) != target.get(key) {
            let ran = target.get(key).map_or(Ran::Nothing, |value| Ran::Value(Value::Text(value.to_string())));
            edits.push(Edit { name: format!("target.{key}"), ran });
        }
    }
    for field in &screen.fields {
        let sent = asked.draft.iter().find(|filled| filled.field.name == field.name).map(|filled| &filled.value);
        let before = sent.or_else(|| saved.get(field.name));
        let ran = match draft.get(field.name) {
            Some(value) if before == Some(value) => continue,
            Some(value) => Ran::Value(value.clone()),
            None if sent.is_some() => Ran::Nothing,
            None => continue,
        };
        edits.push(Edit { name: field.name.to_string(), ran });
    }
    let hidden = screen.user_only.iter().filter(|name| user_filled.contains(name));
    edits.extend(hidden.map(|name| Edit { name: (*name).to_string(), ran: Ran::Hidden }));
    edits
}
