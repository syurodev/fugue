//! A made-up module that an agent can open (FUG-515): a connection form with two secrets, in the Database slot. It is
//! also the example for the author of a module's screen: what `DemoForm` does with its `AgentFill` is what a module has
//! to do. `agent_demo_scenes.rs` plays requests to it under `FUGUE_DEMO`.
//!
//! Purpose: the place the frames are seen. Owner: the app crate (FUG-515). Callers: the frame, in the demo.

use std::collections::BTreeMap;

use fugue_store::{AgentField, AgentFieldKind, AgentFieldRole, AgentFill, AgentLoad, AgentRequest, AgentScreen, AgentValue, FieldValue};
use fugue_store::{SecretState, SlotKind};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, SharedString, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{h_flex, v_flex};
use ui_kit::{button, form_column, px, secret_note, text_input, ButtonKind, ControlSize, FormField, Tokens, TEXT_SM};

#[path = "agent_demo_scenes.rs"]
mod scenes;
pub(crate) use scenes::start;

/// The id of the made-up saved item; a new one that is saved gets the next number.
const ITEM: &str = "1";
/// The text fields: name, label, kind, role and the value saved for `ITEM` at first.
const FIELDS: [(&str, &str, AgentFieldKind, AgentFieldRole, &str); 5] = [
    ("name", "Name", AgentFieldKind::Text, AgentFieldRole::None, "Acme production"),
    ("host", "Host", AgentFieldKind::HostName, AgentFieldRole::Endpoint, "db.acme.test"),
    ("port", "Port", AgentFieldKind::Int, AgentFieldRole::Endpoint, "5432"),
    ("user", "User", AgentFieldKind::Text, AgentFieldRole::Endpoint, "reporter"),
    ("ca", "CA certificate", AgentFieldKind::Path, AgentFieldRole::TrustAnchor, "/etc/acme/ca.pem"),
];
const SAVED: &str = "Saved.";
const SAVED_WITHOUT: &str = "Saved. Stored secrets were removed.";
/// The secret fields: label, what the note calls it, and the ids of the two.
const SECRETS: [(&str, &str, &str); 2] =
    [("Password", "password", "demo-secret-note"), ("Access token", "access token", "demo-token-note")];

/// A value in the shape it is saved in: trimmed, a host in lower case, and the default port where none is given.
fn normal(name: &str, value: &str) -> String {
    let value = value.trim();
    match name {
        "host" => value.to_lowercase(),
        "port" if value.is_empty() => "5432".to_owned(),
        _ => value.to_owned(),
    }
}

struct Input {
    name: &'static str,
    label: &'static str,
    state: Entity<InputState>,
    /// What the form put there: anything else is the user's.
    put: String,
}

/// A saved item of the made-up store: its values, in the order of `FIELDS`, and which of its secrets are stored.
struct Record {
    values: Vec<String>,
    stored: [bool; 2],
}

/// What the store holds at first.
fn first_records() -> Vec<Record> {
    vec![Record { values: FIELDS.map(|field| field.4.to_owned()).into(), stored: [true; 2] }]
}

pub(crate) struct DemoForm {
    inputs: Vec<Input>,
    secrets: [Entity<InputState>; 2],
    fill: Option<AgentFill>,
    /// Which saved item is in the form.
    open: Option<usize>,
    /// An agent's request with load on click waits for the click.
    waiting: bool,
    dirty: bool,
    /// The made-up store. The item with id "1" is the first.
    records: Vec<Record>,
    /// What the last Save did.
    said: Option<&'static str>,
}

impl DemoForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = FIELDS.map(|(name, label, ..)| {
            let state = cx.new(|cx| InputState::new(window, cx));
            cx.subscribe(&state, move |this: &mut Self, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let now = state.read(cx).value().to_string();
                    this.changed(name, &now, cx);
                }
            })
            .detach();
            Input { name, label, state, put: String::new() }
        });
        let secrets = SECRETS.map(|(_, name, _)| {
            let state = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(format!("Type the {name}")));
            // What is said about a stored secret depends on whether a new one is typed.
            cx.subscribe(&state, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            state
        });
        let (inputs, records) = (inputs.into(), first_records());
        Self { inputs, secrets, fill: None, open: None, waiting: false, dirty: false, records, said: None }
    }

    /// Where the item that `target` names is in the store; `None` for a new one and for one that is not there.
    fn at(&self, target: &BTreeMap<String, String>) -> Option<usize> {
        let at = target.get("id")?.parse::<usize>().ok()?.checked_sub(1)?;
        (at < self.records.len()).then_some(at)
    }

    /// The user changed a field.
    fn changed(&mut self, name: &str, now: &str, cx: &mut Context<Self>) {
        self.dirty |= self.inputs.iter().any(|input| input.name == name && input.put != now);
        if let Some(fill) = &mut self.fill {
            fill.edited(name);
        }
        self.said = None;
        cx.notify();
    }

    /// Puts into every field what `value` says of it, and empties the secrets.
    fn load(&mut self, value: impl Fn(usize, &str) -> Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        for (at, input) in self.inputs.iter_mut().enumerate() {
            input.put = value(at, input.name).unwrap_or_default();
            let put = input.put.clone();
            input.state.update(cx, |state, cx| state.set_value(put, window, cx));
        }
        for secret in &self.secrets {
            secret.update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    /// Opens the saved item at `at`.
    fn open_record(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.records[at].values.clone();
        self.load(|field, _| values.get(field).cloned(), window, cx);
        self.open = Some(at);
    }

    /// Opens the first saved item.
    fn open_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_record(0, window, cx);
    }

    /// The item the request names as it is saved now, or an empty form; then the draft of `fill`.
    fn put_in(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        let request = fill.request().clone();
        let item = self.at(&request.target);
        let saved = item.map(|at| self.records[at].values.clone()).unwrap_or_default();
        let drafted = |name: &str| {
            let field = request.draft.iter().find(|field| field.name == name)?;
            match &field.value {
                AgentValue::Text(text) => Some(text.clone()),
                AgentValue::List(_) => None,
            }
        };
        self.load(|at, name| drafted(name).or_else(|| saved.get(at).cloned()), window, cx);
        (self.open, self.waiting) = (item, false);
        self.dirty = fill.filled();
        self.fill = Some(fill);
    }

    /// Save, into the made-up store: over the item in the form, or as a new one. With `fails` nothing is written and the
    /// fill stays. Says of each secret whether the stored one was dropped.
    fn save(&mut self, fails: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<bool> {
        // Before the click nothing is open, and an empty form that nobody touched has nothing to write.
        let empty = self.open.is_none() && self.fill.is_none() && !self.unsaved(cx);
        if self.waiting || empty {
            return vec![false; SECRETS.len()];
        }
        let typed = self.secrets.each_ref().map(|secret| !secret.read(cx).value().is_empty());
        let dropped = typed.map(|typed| self.drops_secret(typed, cx));
        if fails {
            return dropped.into();
        }
        let values = FIELDS.map(|field| normal(field.0, &self.value(field.0, cx).unwrap_or_default())).into();
        let before = self.open.map_or([false; 2], |at| self.records[at].stored);
        let record = Record { values, stored: std::array::from_fn(|at| typed[at] || (before[at] && !dropped[at])) };
        let at = match self.open {
            Some(at) => {
                self.records[at] = record;
                at
            }
            None => {
                self.records.push(record);
                self.records.len() - 1
            }
        };
        self.open_record(at, window, cx);
        (self.fill, self.dirty) = (None, false);
        self.said = Some(if dropped.contains(&true) { SAVED_WITHOUT } else { SAVED });
        cx.notify();
        dropped.into()
    }

    /// A value was changed, or a secret typed.
    fn unsaved(&self, cx: &App) -> bool {
        self.dirty || self.secrets.iter().any(|secret| !secret.read(cx).value().is_empty())
    }

    fn value(&self, name: &str, cx: &App) -> Option<String> {
        let input = self.inputs.iter().find(|input| input.name == name)?;
        Some(input.state.read(cx).value().to_string())
    }
}

/// True where the form can hold what `draft` says of its fields: a text each, and a number for the port.
fn takable(draft: &[AgentField]) -> bool {
    draft.iter().filter(|field| FIELDS.iter().any(|own| own.0 == field.name)).all(|field| match &field.value {
        AgentValue::Text(text) => field.name != "port" || text.trim().is_empty() || text.trim().parse::<u16>().is_ok(),
        AgentValue::List(_) => false,
    })
}

/// The text of a value of this form, which has no list.
fn text(value: &FieldValue) -> String {
    match value {
        FieldValue::Text(text) => text.clone(),
        FieldValue::List(_) => String::new(),
    }
}

impl AgentScreen for DemoForm {
    const IDS: &'static [&'static str] = &["demo.connection"];
    const SLOT: SlotKind = SlotKind::Database;

    fn show(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        let request = fill.request().clone();
        // Everything is checked before anything is set. No such item, or a value the form cannot take: refused, and
        // the page stays as it is.
        if request.target.contains_key("id") && self.at(&request.target).is_none() || !takable(&request.draft) {
            return;
        }
        self.said = None;
        if request.load == AgentLoad::OnClick && !request.target.is_empty() {
            // Nothing is opened before the click; the draft waits.
            self.load(|_, _| None, window, cx);
            (self.open, self.waiting, self.dirty) = (None, true, fill.filled());
            self.fill = Some(fill);
        } else {
            self.put_in(fill, window, cx);
        }
        cx.notify();
    }

    fn holds(&self, field: &str, cx: &App) -> Option<FieldValue> {
        // Nothing is in the form before an item is opened or a draft is put into it.
        if self.waiting || (self.open.is_none() && self.fill.is_none()) {
            return None;
        }
        Some(normal(field, &self.value(field, cx)?).into())
    }

    fn secrets(&self, request: &AgentRequest, cx: &App) -> Vec<SecretState> {
        let stored = self.at(&request.target).map_or([false; 2], |at| self.records[at].stored);
        let state = |(stored, secret): (bool, &Entity<InputState>)| SecretState { stored, typed: !secret.read(cx).value().is_empty() };
        stored.into_iter().zip(&self.secrets).map(state).collect()
    }

    fn holds_unsaved(&self, _: &AgentRequest, cx: &App) -> bool {
        self.unsaved(cx)
    }

    fn showing<'a>(&'a self, _: &'a App) -> Option<&'a AgentFill> {
        self.fill.as_ref()
    }

    fn saved(&self, request: &AgentRequest, field: &str, _: &App) -> Option<FieldValue> {
        let item = &self.records[self.at(&request.target)?];
        let at = FIELDS.iter().position(|each| each.0 == field)?;
        item.values.get(at).cloned().map(FieldValue::Text)
    }

    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.fill, self.said) = (None, None);
        (self.open, self.waiting, self.dirty) = (None, false, false);
        // The saved items are read again from the vault after the unlock.
        self.records = first_records();
        self.load(|_, _| None, window, cx);
    }
}

impl Render for DemoForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filled = |name: &str| self.fill.as_ref().is_some_and(|fill| fill.is_agents(name));
        let fields: Vec<FormField> = self
            .inputs
            .iter()
            .map(|input| FormField::new(input.label, text_input(&input.state, ControlSize::Default)).filled_by_agent(filled(input.name)))
            .collect();
        let held = |name: &str| self.holds(name, cx).map(|value| text(&value)).unwrap_or_default();
        let (host, port) = (held("host"), held("port"));
        let place = if host.is_empty() { String::new() } else { format!("{host}:{port}") };
        let secrets: Vec<_> = SECRETS
            .iter()
            .zip(&self.secrets)
            .map(|(&(label, name, id), state)| {
                let field = FormField::new(label, text_input(state, ControlSize::Default));
                v_flex().w_full().gap_1().child(field).children(secret_note(id, name, &place, cx))
            })
            .collect();
        let muted = Tokens::of(cx).fg_muted;
        let open = self.waiting.then(|| {
            let open = button("demo-open", "Open connection", ButtonKind::Bordered, ControlSize::Default);
            open.on_click(cx.listener(|this, _, window, cx| {
                if let Some(fill) = this.fill.take() {
                    this.put_in(fill, window, cx);
                }
            }))
        });
        let save = button("demo-save", "Save", ButtonKind::Primary, ControlSize::Default);
        let save = save.on_click(cx.listener(|this, _, window, cx| {
            this.save(false, window, cx);
        }));
        let said = self.said.map(|said| div().text_size(px(TEXT_SM)).text_color(muted).child(SharedString::from(said)));
        let actions = h_flex().w_full().flex_wrap().items_center().gap_2().children(open).child(save).children(said);
        let form = v_flex().w_full().gap_3().py_3().debug_selector(|| "demo-fields".into());
        let form = form.children(fields).children(secrets).child(actions);
        // The whole of the slot's body, so that the form scrolls in what the frames above it leave.
        div().id("demo-form").size_full().overflow_y_scrollbar().child(form_column(form))
    }
}

#[cfg(test)]
#[path = "agent_demo_tests.rs"]
mod tests;
