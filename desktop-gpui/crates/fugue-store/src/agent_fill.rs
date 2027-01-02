//! What an agent put into one page (FUG-515), as a module holds it: which values are still the agent's, which of them
//! differ from the saved ones, and whether saving now has to drop the stored secret. Plain data: it draws nothing,
//! reads nothing and logs nothing, and its `Debug` prints counts only.
//!
//! How a module uses it:
//!
//! 1. The frame makes it and hands it to `AgentScreen::show`. The module puts `request().draft` into its form, keeps
//!    the `AgentFill` and gives it back from `AgentScreen::showing`, until the page is saved, discarded or replaced.
//! 2. Beside the label of each field it draws the mark (`ui_kit::FormField::filled_by_agent`, or
//!    `ui_kit::agent_marker`) while `is_agents` says so.
//! 3. When the value of a field changes it calls `edited` with the value the form holds now, as it would save it, and
//!    notifies. The value the agent gave changes nothing, so setting the form from the draft is no edit.
//! 4. Where it only learns a saved value after `show` (an item that `load` on click has not opened), it says it with
//!    `know_saved`. A value that stays unknown counts as different: the stored secret is then dropped.
//! 5. On Save of a saved item it sends `clear_secret` when `drops_secret` says so.
//!
//! ```text
//! fn show(&mut self, fill: AgentFill, window, cx) {
//!     for field in &fill.request().draft { self.set(&field.name, &field.value, window, cx); }
//!     self.fill = Some(fill);
//! }
//! // on a change of the host field:
//! if let Some(fill) = &mut self.fill { fill.edited("host", self.host(cx)); cx.notify(); }
//! // drawing it:
//! FormField::new("Host", input).filled_by_agent(self.fill.as_ref().is_some_and(|f| f.is_agents("host")))
//! // on Save:
//! let clear = self.fill.as_ref().is_some_and(|f| f.drops_secret(!self.password(cx).is_empty()));
//! ```
//!
//! A list field is one field: it is the agent's until any part of it changes, and it decides where the secret goes
//! when the field itself or any attribute of an entry does. Compare lists in one shape: give, for each saved entry, the
//! attributes the draft's entries have. One that the draft does not have reads as a difference.

use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldRole, AgentRequest, AgentValue};

/// The value of one field: a text, or the entries of a list as the names and values of their attributes. The order of
/// the attributes of an entry is free.
#[derive(Clone)]
pub enum FieldValue {
    Text(String),
    List(Vec<Vec<(String, String)>>),
}

impl PartialEq for FieldValue {
    fn eq(&self, other: &Self) -> bool {
        fn sorted(entry: &[(String, String)]) -> Vec<&(String, String)> {
            let mut all: Vec<_> = entry.iter().collect();
            all.sort();
            all
        }
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::List(a), Self::List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| sorted(a) == sorted(b)),
            _ => false,
        }
    }
}

impl Eq for FieldValue {}

impl std::fmt::Debug for FieldValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(_) => f.write_str("Text(..)"),
            Self::List(entries) => write!(f, "List({})", entries.len()),
        }
    }
}

impl From<String> for FieldValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for FieldValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<&AgentValue> for FieldValue {
    fn from(value: &AgentValue) -> Self {
        // The link lets no list into an entry of a list.
        let text = |field: &AgentField| match &field.value {
            AgentValue::Text(text) => text.clone(),
            AgentValue::List(_) => String::new(),
        };
        match value {
            AgentValue::Text(text) => Self::Text(text.clone()),
            AgentValue::List(entries) => {
                Self::List(entries.iter().map(|entry| entry.iter().map(|field| (field.name.clone(), text(field))).collect()).collect())
            }
        }
    }
}

impl FieldValue {
    /// The value as lines to show: a text is one, a list one for each attribute of each entry, numbered by its entry.
    /// `label` names an attribute.
    fn lines(&self, label: impl Fn(&str) -> String) -> Vec<String> {
        match self {
            Self::Text(text) => vec![text.clone()],
            Self::List(entries) => entries
                .iter()
                .enumerate()
                .flat_map(|(at, entry)| {
                    let at = at + 1;
                    let empty = entry.is_empty().then(|| format!("{at}. (no values)"));
                    empty.into_iter().chain(entry.iter().map(move |(name, value)| (at, name, value)).map(|(at, name, value)| {
                        let named = label(name);
                        format!("{at}. {named}: {value}")
                    }))
                })
                .collect(),
        }
    }
}

/// One field that would change a saved item.
#[derive(Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub label: String,
    /// The saved value as lines; `None` where the module does not know it.
    pub old: Option<Vec<String>>,
    pub new: Vec<String>,
    /// It decides where the stored secret is sent, or as whom.
    pub endpoint: bool,
    /// It decides what is trusted there.
    pub trust_anchor: bool,
}

#[derive(Clone)]
struct Filled {
    theirs: FieldValue,
    saved: Option<FieldValue>,
    /// What the user put in its place.
    mine: Option<FieldValue>,
}

impl Filled {
    fn now(&self) -> &FieldValue {
        self.mine.as_ref().unwrap_or(&self.theirs)
    }
}

/// What one request put into a page.
#[derive(Clone)]
pub struct AgentFill {
    request: Rc<AgentRequest>,
    /// One for each field of the draft, in its order.
    fields: Vec<Filled>,
}

impl std::fmt::Debug for AgentFill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let edited = self.fields.iter().filter(|field| field.mine.is_some()).count();
        write!(f, "AgentFill {{ request: {:?}, fields: {}, edited: {edited} }}", self.request, self.fields.len())
    }
}

/// Whether the field, or any attribute in it, has one of the two roles.
fn has_role(field: &AgentField, role: AgentFieldRole) -> bool {
    let nested = match &field.value {
        AgentValue::Text(_) => false,
        AgentValue::List(entries) => entries.iter().flatten().any(|attribute| attribute.role == role),
    };
    field.role == role || nested
}

impl AgentFill {
    /// The fill of `request`, where `saved` says the saved value of a field of the item it names, if it is known.
    pub fn new(request: Rc<AgentRequest>, mut saved: impl FnMut(&str) -> Option<FieldValue>) -> Self {
        let saved_item = !request.target.is_empty();
        let fields = request.draft.iter().map(|field| Filled {
            theirs: FieldValue::from(&field.value),
            saved: if saved_item { saved(&field.name) } else { None },
            mine: None,
        });
        Self { fields: fields.collect(), request }
    }

    /// The request: what to show, and the draft to put into the form.
    pub fn request(&self) -> &Rc<AgentRequest> {
        &self.request
    }

    /// True when the agent put values into the page.
    pub fn filled(&self) -> bool {
        !self.fields.is_empty()
    }

    /// True when those values are for an item that is saved already.
    pub fn saved_item(&self) -> bool {
        self.filled() && !self.request.target.is_empty()
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.request.draft.iter().position(|field| field.name == name)
    }

    /// The saved value of `field`, learned after `show`. One already known stays: it is the value from before the fill.
    pub fn know_saved(&mut self, field: &str, value: impl Into<FieldValue>) {
        let saved_item = self.saved_item();
        if let Some(at) = self.at(field).filter(|_| saved_item) {
            self.fields[at].saved.get_or_insert_with(|| value.into());
        }
    }

    /// The form holds `now` in `field`. True when that takes the agent's mark away.
    pub fn edited(&mut self, field: &str, now: impl Into<FieldValue>) -> bool {
        let Some(at) = self.at(field) else { return false };
        let (now, held) = (now.into(), &mut self.fields[at]);
        if held.mine.is_none() && now == held.theirs {
            return false;
        }
        held.mine.replace(now).is_none()
    }

    /// True while the value of `field` is still the agent's: the form draws the mark. Gone at the first edit, also when
    /// the user types the same value again.
    pub fn is_agents(&self, field: &str) -> bool {
        self.at(field).is_some_and(|at| self.fields[at].mine.is_none())
    }

    /// The fields of a saved item that the agent's values would change, those that decide where the secret goes or what
    /// is trusted first. Empty for a new item.
    pub fn changes(&self) -> Vec<FieldChange> {
        if !self.saved_item() {
            return Vec::new();
        }
        let differs = |held: &Filled| held.mine.is_none() && held.saved.as_ref() != Some(&held.theirs);
        let mut changes: Vec<FieldChange> = self
            .request
            .draft
            .iter()
            .zip(&self.fields)
            .filter(|(_, held)| differs(held))
            .map(|(field, held)| {
                let label = |name: &str| {
                    let AgentValue::List(entries) = &field.value else { return name.to_owned() };
                    let found = entries.iter().flatten().find(|attribute| attribute.name == name && !attribute.label.is_empty());
                    found.map_or_else(|| name.to_owned(), |attribute| attribute.label.clone())
                };
                FieldChange {
                    label: if field.label.is_empty() { field.name.clone() } else { field.label.clone() },
                    old: held.saved.as_ref().map(|saved| saved.lines(label)),
                    new: held.theirs.lines(label),
                    endpoint: has_role(field, AgentFieldRole::Endpoint),
                    trust_anchor: has_role(field, AgentFieldRole::TrustAnchor),
                }
            })
            .collect();
        changes.sort_by_key(|change| !(change.endpoint || change.trust_anchor));
        changes
    }

    /// True when saving now must drop the stored secret: a field that decides where it is sent, or what is trusted
    /// there, still holds the agent's value, that value differs from the saved one, and the user typed no new secret. A
    /// value is judged as the form holds it, so one typed again by hand counts as the agent's does.
    pub fn drops_secret(&self, new_secret_typed: bool) -> bool {
        if new_secret_typed || !self.saved_item() {
            return false;
        }
        self.request.draft.iter().zip(&self.fields).any(|(field, held)| {
            let decides = has_role(field, AgentFieldRole::Endpoint) || has_role(field, AgentFieldRole::TrustAnchor);
            decides && *held.now() == held.theirs && held.saved.as_ref() != Some(&held.theirs)
        })
    }
}

#[cfg(test)]
#[path = "agent_fill_tests.rs"]
mod tests;
