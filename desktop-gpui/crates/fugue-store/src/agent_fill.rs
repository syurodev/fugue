//! What an agent put into one page (FUG-515): the mark beside each field it filled, what saving would change, and
//! when a stored secret must go. Plain data: it draws nothing, reads nothing and logs nothing.
//!
//! The secret rule: a stored secret is dropped when a field of the fill that decides where it is sent, or what is
//! trusted there, differs from the saved value now, whoever typed it last. A saved value that is not known differs.
//!
//! ```text
//! fn show(&mut self, fill: AgentFill, window, cx) {
//!     if !self.can_take(fill.request()) { return; }          // check everything before setting anything
//!     self.reset_to_saved(&fill.request().target, window, cx); // or empty it: never over an earlier draft
//!     self.put(&fill.request().draft, window, cx);             // a read to wait for comes after the reset, never before
//!     self.fill = Some(fill);                                  // until a save has succeeded
//!     cx.notify();
//! }
//! // when the user changes the host, not when `show` sets it:
//! if let Some(fill) = &mut self.fill { fill.edited("host"); }
//! // drawing it:
//! FormField::new("Host", input).filled_by_agent(self.fill.as_ref().is_some_and(|f| f.is_agents("host")))
//! // on Save, Test, Connect (all that send a stored secret with the form's values), for each secret:
//! let drop = self.drops_secret(typed_a_new_one, cx);           // `AgentScreen`'s; a child form asks `AgentFill`'s
//! ```
//!
//! Owner: the store crate. Callers: `fugue-app` and the modules' screens.

use std::rc::Rc;

use fugue_hostlink::{AgentField, AgentFieldRole, AgentRequest, AgentValue};

use crate::agent_value::{FieldValue, Lines};

/// One field that would change a saved item.
#[derive(Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub label: String,
    /// The saved value as lines; `None` where the module does not know it.
    pub old: Option<Vec<String>>,
    pub new: Vec<String>,
    /// It decides where the stored secret is sent, or as whom.
    pub endpoint: bool,
    /// `endpoint` for a list nobody gave that role: it may move the secret.
    pub unsure: bool,
    /// It decides what is trusted there.
    pub trust_anchor: bool,
    /// What cannot be seen in `new`, in words of the app: a letter of another script.
    pub notes: Vec<String>,
}

/// What saving would change of a saved item.
#[derive(Default)]
pub struct Changes {
    /// How many fields, also those with no row.
    pub total: usize,
    /// Those that decide what is trusted first, then where the secret goes, then the lists that may, then the rest.
    pub rows: Vec<FieldChange>,
}

#[derive(Clone)]
struct Filled {
    name: String,
    label: String,
    /// The names and labels of the attributes of a list.
    attributes: Vec<(String, String)>,
    /// The attributes of a list that decide where the secret goes or what is trusted.
    deciding: Vec<String>,
    /// The field or an attribute of it has the role of an endpoint.
    endpoint: bool,
    trust_anchor: bool,
    list: bool,
    /// The value as the agent sent it.
    theirs: FieldValue,
    edited: bool,
}

impl Filled {
    fn new(name: String, label: String, role: AgentFieldRole, value: &AgentValue) -> Self {
        let entries: &[Vec<AgentField>] = match value {
            AgentValue::Text(_) => &[],
            AgentValue::List(entries) => entries,
        };
        let (mut attributes, mut deciding) = (Vec::<(String, String)>::new(), Vec::<String>::new());
        for attribute in entries.iter().flatten() {
            if !attribute.label.is_empty() && !attributes.iter().any(|(name, _)| *name == attribute.name) {
                attributes.push((attribute.name.clone(), attribute.label.clone()));
            }
            if attribute.role != AgentFieldRole::None && !deciding.contains(&attribute.name) {
                deciding.push(attribute.name.clone());
            }
        }
        let has = |wanted| role == wanted || entries.iter().flatten().any(|attribute| attribute.role == wanted);
        let (endpoint, trust_anchor) = (has(AgentFieldRole::Endpoint), has(AgentFieldRole::TrustAnchor));
        let (list, theirs) = (matches!(value, AgentValue::List(_)), FieldValue::from(value));
        Self { name, label, attributes, deciding, endpoint, trust_anchor, list, theirs, edited: false }
    }

    /// A list nobody gave a role may still say where the secret goes: an emptied one carries no role at all.
    fn unsure(&self) -> bool {
        self.list && !self.endpoint && !self.trust_anchor
    }

    fn decides(&self) -> bool {
        self.endpoint || self.trust_anchor || self.unsure()
    }

    /// Where its row stands, so that the rows of one caption stand together.
    fn rank(&self) -> u8 {
        match (self.trust_anchor, self.endpoint, self.unsure()) {
            (true, ..) => 0,
            (_, true, _) => 1,
            (_, _, true) => 2,
            _ => 3,
        }
    }

    /// What the field is called on the page.
    fn title(&self) -> &str {
        if self.label.is_empty() {
            &self.name
        } else {
            &self.label
        }
    }

    /// The value now and the saved one, where the two differ. A form that holds nothing yet counts as the agent sent.
    fn differs(
        &self,
        holds: &impl Fn(&str) -> Option<FieldValue>,
        saved: &impl Fn(&str) -> Option<FieldValue>,
    ) -> Option<(FieldValue, Option<FieldValue>)> {
        let (now, before) = (holds(&self.name).unwrap_or_else(|| self.theirs.clone()), saved(&self.name));
        (before.as_ref() != Some(&now)).then_some((now, before))
    }

    /// The row of this field, where `now` is not the saved value.
    fn change(&self, now: &FieldValue, saved: Option<&FieldValue>) -> FieldChange {
        let label = |name: &str| self.attributes.iter().find(|(attribute, _)| attribute == name).map(|(_, label)| label.as_str());
        let deciding = |name: &str| self.deciding.iter().any(|attribute| attribute == name);
        let new = now.lines(&Lines { other: saved, label: &label, deciding: &deciding });
        FieldChange {
            label: self.title().to_owned(),
            old: saved.map(|saved| saved.lines(&Lines { other: Some(now), label: &label, deciding: &deciding }).lines),
            new: new.lines,
            endpoint: self.endpoint || self.unsure(),
            unsure: self.unsure(),
            trust_anchor: self.trust_anchor,
            notes: new.notes,
        }
    }
}

/// What one request put into a page.
#[derive(Clone)]
pub struct AgentFill {
    request: Rc<AgentRequest>,
    /// The target is a place the page works at, not an item that saving the page writes over.
    place: bool,
    refused: bool,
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
    /// The fill of `request`; `place` is what `AgentScreen::target_is_place` says of it.
    pub fn new(request: Rc<AgentRequest>, place: bool) -> Self {
        let field = |field: &AgentField| Filled::new(field.name.clone(), field.label.clone(), field.role, &field.value);
        Self { fields: request.draft.iter().map(field).collect(), place, refused: false, request }
    }

    /// The request: what to show, and the draft to put into the form.
    pub fn request(&self) -> &Rc<AgentRequest> {
        &self.request
    }

    /// True when the agent put values into the page.
    pub fn filled(&self) -> bool {
        !self.request.draft.is_empty()
    }

    /// True when those values are for an item that saving the page writes over.
    pub fn saved_item(&self) -> bool {
        self.filled() && !self.place && !self.request.target.is_empty()
    }

    /// True when the target is a place.
    pub fn is_at_place(&self) -> bool {
        self.place
    }

    /// The request turned out, after `show`, to be one the screen cannot take (the item is gone when it was read).
    /// Leave nothing of it in the form, notify, and keep giving the fill from `showing` until the page shows something
    /// else (another request, the user's own move, a lock): the frame tells the user once.
    pub fn refuse(&mut self) {
        self.refused = true;
    }

    pub fn is_refused(&self) -> bool {
        self.refused
    }

    fn at(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }

    /// A field the form changed because of what was filled (a mode from a new host): it is marked, listed and judged
    /// as the draft's are. `value` is what the form holds. A field of the draft keeps the stronger role of the two.
    pub fn derive(&mut self, name: &str, label: &str, role: AgentFieldRole, value: impl Into<String>) {
        let mut field = Filled::new(name.to_owned(), label.to_owned(), role, &AgentValue::Text(value.into()));
        match self.at(name) {
            Some(at) => {
                let before = &self.fields[at];
                // A list that was only perhaps deciding stays so.
                field.endpoint |= before.endpoint || before.unsure();
                field.trust_anchor |= before.trust_anchor;
                self.fields[at] = field;
            }
            None => self.fields.push(field),
        }
    }

    /// The user changed `field`. True when that takes the agent's mark away.
    pub fn edited(&mut self, field: &str) -> bool {
        let Some(at) = self.at(field) else { return false };
        !std::mem::replace(&mut self.fields[at].edited, true)
    }

    /// True while the value of `field` is still the agent's: the form draws the mark. Gone at the first edit, also when
    /// the user types the same value again.
    pub fn is_agents(&self, field: &str) -> bool {
        self.at(field).is_some_and(|at| !self.fields[at].edited)
    }

    /// What saving would change of the saved item in the fields of this fill, with at most `rows` rows written. `holds`
    /// is what the form holds now, where it holds nothing yet the value the agent sent counts; `saved` is the saved
    /// record now. Nothing for a new item or a place.
    pub fn changes(&self, holds: impl Fn(&str) -> Option<FieldValue>, saved: impl Fn(&str) -> Option<FieldValue>, rows: usize) -> Changes {
        if !self.saved_item() {
            return Changes::default();
        }
        let mut differing: Vec<(&Filled, FieldValue, Option<FieldValue>)> =
            self.fields.iter().filter_map(|field| field.differs(&holds, &saved).map(|(now, before)| (field, now, before))).collect();
        differing.sort_by_key(|(field, ..)| field.rank());
        let total = differing.len();
        let rows = differing.into_iter().take(rows).map(|(field, now, before)| field.change(&now, before.as_ref()));
        Changes { total, rows: rows.collect() }
    }

    /// The names, as the page calls them, of the fields that decide and differ from the saved value now, whoever typed
    /// them last. A saved value that is not known differs. It holds for a place too.
    pub fn moved(&self, holds: impl Fn(&str) -> Option<FieldValue>, saved: impl Fn(&str) -> Option<FieldValue>) -> Vec<&str> {
        if self.request.target.is_empty() {
            return Vec::new();
        }
        let differs = |field: &&Filled| field.decides() && field.differs(&holds, &saved).is_some();
        self.fields.iter().filter(differs).map(Filled::title).collect()
    }

    /// The secret rule: a stored secret goes when a field that decides has moved and no new one is `typed` for it.
    /// `holds` and `saved` are as for `changes`. A form that is the registered view asks
    /// `AgentScreen::drops_secret`; one that is a child of it asks here, with its own values. Before a draft is in a
    /// form, the question compares the value as the agent sent it (its spaces and letter case too), so it may say a
    /// secret goes that a save then keeps.
    pub fn drops_secret(
        &self,
        typed: bool,
        holds: impl Fn(&str) -> Option<FieldValue>,
        saved: impl Fn(&str) -> Option<FieldValue>,
    ) -> bool {
        !typed && !self.moved(holds, saved).is_empty()
    }
}

#[cfg(test)]
#[path = "agent_fill_tests.rs"]
mod tests;
