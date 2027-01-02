//! What an agent put into one page (FUG-515), as a module holds it: which values are still the agent's, which of them
//! differ from the saved ones, and whether saving now has to drop a stored secret. Plain data: it draws nothing, reads
//! nothing and logs nothing, and its `Debug` prints counts only.
//!
//! The secret is judged from what the form holds at the moment of asking, not from a history of edits. What a module
//! forgets to say is taken to be the agent's, or not saved: it then asks the user for a secret once too often, and
//! never sends one where the agent chose.
//!
//! ```text
//! fn show(&mut self, mut fill: AgentFill, window, cx) {
//!     // The saved item as read now, or an empty form; then the draft. Never over an earlier draft or the user's edits.
//!     self.reset_to_saved(&fill.request().target, window, cx);
//!     for field in &fill.request().draft { self.set(&field.name, &field.value, window, cx); }
//!     // What the form really holds now, after its own trimming, lower case and default port.
//!     fill.applied(|name| self.holds(name, cx));
//!     self.fill = Some(fill);
//!     cx.notify();
//! }
//! // on a change of the host field:
//! if let Some(fill) = &mut self.fill { fill.edited("host", self.host(cx)); }
//! // drawing it:
//! FormField::new("Host", input).filled_by_agent(self.fill.as_ref().is_some_and(|f| f.is_agents("host")))
//! // on Save, for each secret field:
//! let clear = self.fill.as_ref().is_some_and(|f| f.drops_secret(|name| self.holds(name, cx), typed));
//! ```
//!
//! A list field is one field. It always decides where the secret goes: an emptied list and an entry that leaves an
//! attribute out carry no role that would say so.
//!
//! Owner: the store crate. Callers: `fugue-app` and the modules' screens.

use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldRole, AgentRequest, AgentValue};

use crate::agent_value::FieldValue;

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

/// What saving would change of a saved item.
#[derive(Default)]
pub struct Changes {
    /// How many fields, also those with no row.
    pub total: usize,
    /// Those that decide what is trusted first, then where the secret goes, then the rest.
    pub rows: Vec<FieldChange>,
}

#[derive(Clone)]
struct Filled {
    name: String,
    label: String,
    /// The names and labels of the attributes of a list.
    attributes: Vec<(String, String)>,
    endpoint: bool,
    trust_anchor: bool,
    /// The value as the agent sent it.
    theirs: FieldValue,
    /// What the form held once the draft was in it, where the module said.
    put: Option<FieldValue>,
    saved: Option<FieldValue>,
    edited: bool,
}

impl Filled {
    fn new(name: String, label: String, role: AgentFieldRole, value: &AgentValue) -> Self {
        let list: &[Vec<AgentField>] = match value {
            AgentValue::Text(_) => &[],
            AgentValue::List(entries) => entries,
        };
        let mut attributes: Vec<(String, String)> = Vec::new();
        for attribute in list.iter().flatten().filter(|attribute| !attribute.label.is_empty()) {
            if !attributes.iter().any(|(name, _)| *name == attribute.name) {
                attributes.push((attribute.name.clone(), attribute.label.clone()));
            }
        }
        let has = |wanted| role == wanted || list.iter().flatten().any(|attribute| attribute.role == wanted);
        let trust_anchor = has(AgentFieldRole::TrustAnchor);
        let endpoint = has(AgentFieldRole::Endpoint) || (matches!(value, AgentValue::List(_)) && !trust_anchor);
        let theirs = FieldValue::from(value);
        Self { name, label, attributes, endpoint, trust_anchor, theirs, put: None, saved: None, edited: false }
    }

    fn decides(&self) -> bool {
        self.endpoint || self.trust_anchor
    }

    /// The value a save would write, while it is still the agent's and not the saved one. `now` is what the form holds.
    fn standing(&self, now: Option<FieldValue>) -> Option<FieldValue> {
        let now = match now {
            Some(now) if self.put.as_ref().is_some_and(|put| now != *put && now != self.theirs) => return None,
            Some(now) => now,
            None => self.put.clone().unwrap_or_else(|| self.theirs.clone()),
        };
        (self.saved.as_ref() != Some(&now)).then_some(now)
    }

    fn change(&self, now: &FieldValue) -> FieldChange {
        let label = |name: &str| self.attributes.iter().find(|(attribute, _)| attribute == name).map(|(_, label)| label.as_str());
        FieldChange {
            label: if self.label.is_empty() { self.name.clone() } else { self.label.clone() },
            old: self.saved.as_ref().map(|saved| saved.lines(Some(now), label)),
            new: now.lines(self.saved.as_ref(), label),
            endpoint: self.endpoint,
            trust_anchor: self.trust_anchor,
        }
    }
}

/// What one request put into a page.
#[derive(Clone)]
pub struct AgentFill {
    request: Rc<AgentRequest>,
    /// The target is a place the page works at, not an item that saving the page writes over.
    place: bool,
    /// One for each field of the draft, in its order, and then those the form derived.
    fields: Vec<Filled>,
}

impl std::fmt::Debug for AgentFill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let edited = self.fields.iter().filter(|field| field.edited).count();
        write!(f, "AgentFill {{ request: {:?}, fields: {}, edited: {edited} }}", self.request, self.fields.len())
    }
}

impl AgentFill {
    /// The fill of `request`, where `saved` says the saved value of a field of the item it names, if it is known.
    pub fn new(request: Rc<AgentRequest>, mut saved: impl FnMut(&str) -> Option<FieldValue>) -> Self {
        let saved_item = !request.target.is_empty();
        let fields = request.draft.iter().map(|field| {
            let mut held = Filled::new(field.name.clone(), field.label.clone(), field.role, &field.value);
            held.saved = if saved_item { saved(&field.name) } else { None };
            held
        });
        Self { fields: fields.collect(), place: false, request }
    }

    /// For a screen whose target is a place (`AgentScreen::target_is_place`): there is no saved item to compare with.
    pub fn at_place(mut self) -> Self {
        self.place = true;
        self
    }

    /// The request: what to show, and the draft to put into the form.
    pub fn request(&self) -> &Rc<AgentRequest> {
        &self.request
    }

    /// True when the agent put values into the page.
    pub fn filled(&self) -> bool {
        !self.request.draft.is_empty()
    }

    /// True when those values are for an item that is saved already.
    pub fn saved_item(&self) -> bool {
        self.filled() && !self.place && !self.request.target.is_empty()
    }

    /// True when the target is a place.
    pub fn is_at_place(&self) -> bool {
        self.place
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }

    /// The draft is in the form: `holds` says what each field holds now, as it would be saved. Call it once, right
    /// after filling; a later call changes nothing of what is known already.
    pub fn applied(&mut self, holds: impl Fn(&str) -> Option<FieldValue>) {
        for field in &mut self.fields {
            if field.put.is_none() {
                field.put = holds(&field.name);
            }
        }
    }

    /// The saved value of `field`, from the newest read of the saved record.
    pub fn know_saved(&mut self, field: &str, value: impl Into<FieldValue>) {
        if let Some(at) = self.at(field) {
            self.fields[at].saved = Some(value.into());
        }
    }

    /// A field the form worked out from what was filled (a mode from a new host): it is marked and listed as the
    /// draft's are. `value` is what the form holds. Say its saved value with `know_saved`.
    pub fn derive(&mut self, name: &str, label: &str, role: AgentFieldRole, value: impl Into<String>) {
        let mut field = Filled::new(name.to_owned(), label.to_owned(), role, &AgentValue::Text(value.into()));
        field.put = Some(field.theirs.clone());
        match self.at(name) {
            Some(at) => {
                field.saved = self.fields[at].saved.take();
                self.fields[at] = field;
            }
            None => self.fields.push(field),
        }
    }

    /// The form holds `now` in `field`. True when that takes the agent's mark away.
    pub fn edited(&mut self, field: &str, now: impl Into<FieldValue>) -> bool {
        let Some(at) = self.at(field) else { return false };
        let held = &mut self.fields[at];
        if held.edited || now.into() == *held.put.as_ref().unwrap_or(&held.theirs) {
            return false;
        }
        held.edited = true;
        true
    }

    /// True while the value of `field` is still the agent's: the form draws the mark. Gone at the first edit, also when
    /// the user types the same value again.
    pub fn is_agents(&self, field: &str) -> bool {
        self.at(field).is_some_and(|at| !self.fields[at].edited)
    }

    /// What saving would change of the saved item by the agent's values, with at most `rows` rows written. `holds` is
    /// what the form holds now; `None` from it means as the agent sent it. Nothing for a new item or a place.
    pub fn changes(&self, holds: impl Fn(&str) -> Option<FieldValue>, rows: usize) -> Changes {
        if !self.saved_item() {
            return Changes::default();
        }
        let mut standing: Vec<(&Filled, FieldValue)> =
            self.fields.iter().filter_map(|field| Some((field, field.standing(holds(&field.name))?))).collect();
        standing.sort_by_key(|(field, _)| (!field.trust_anchor, !field.endpoint));
        let total = standing.len();
        Changes { total, rows: standing.into_iter().take(rows).map(|(field, now)| field.change(&now)).collect() }
    }

    /// True when a field that decides where a stored secret is sent, or what is trusted there, holds the agent's value
    /// and that is not the saved one. A value is judged as the form holds it now, so one the user typed to be the
    /// agent's again counts.
    pub fn moves_secret(&self, holds: impl Fn(&str) -> Option<FieldValue>) -> bool {
        self.saved_item() && self.fields.iter().any(|field| field.decides() && field.standing(holds(&field.name)).is_some())
    }

    /// True when saving now must drop this stored secret: the agent moved where it is sent, and the user typed no new
    /// one. Ask once for each secret of the form.
    pub fn drops_secret(&self, holds: impl Fn(&str) -> Option<FieldValue>, new_secret_typed: bool) -> bool {
        !new_secret_typed && self.moves_secret(holds)
    }
}

#[cfg(test)]
#[path = "agent_fill_tests.rs"]
mod tests;
