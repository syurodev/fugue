//! A made-up module that an agent can open (FUG-515): a connection form with two secrets, in the Database slot. It is
//! also the example for the author of a module's screen: what `DemoForm` does with its `AgentFill` is what a module has
//! to do. `agent_demo_scenes.rs` plays requests to it under `FUGUE_DEMO`.
//!
//! Purpose: the place the frames are seen. Owner: the app crate (FUG-515). Callers: the frame, in the demo.

use fugue_store::{AgentField, AgentFieldKind, AgentFieldRole, AgentFill, AgentLoad, AgentRequest, AgentScreen, AgentValue, FieldValue};
use fugue_store::{SecretState, SlotKind};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, SharedString, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{h_flex, v_flex};
use ui_kit::{button, px, secret_note, text_input, ButtonKind, ControlSize, FormField, Tokens, TEXT_SM};

#[path = "agent_demo_scenes.rs"]
mod scenes;
pub(crate) use scenes::start;

/// The id of the made-up saved item.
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

pub(crate) struct DemoForm {
    inputs: Vec<Input>,
    secrets: [Entity<InputState>; 2],
    fill: Option<AgentFill>,
    /// The saved item is in the form.
    open: bool,
    /// An agent's request with load on click waits for the click.
    waiting: bool,
    dirty: bool,
    /// The made-up saved item: its values, and which of its secrets are stored.
    saved: Vec<String>,
    stored: [bool; 2],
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
        let saved = FIELDS.map(|field| field.4.to_owned()).into();
        let (inputs, stored) = (inputs.into(), [true; 2]);
        Self { inputs, secrets, fill: None, open: false, waiting: false, dirty: false, saved, stored, said: None }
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

    /// Opens the saved item.
    fn open_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.saved.clone();
        self.load(|at, _| saved.get(at).cloned(), window, cx);
        self.open = true;
    }

    /// The saved item as it is now, or an empty form; then the draft of `fill`.
    fn put_in(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        let request = fill.request().clone();
        let item = request.target.contains_key("id");
        let saved = self.saved.clone();
        let drafted = |name: &str| {
            let field = request.draft.iter().find(|field| field.name == name)?;
            match &field.value {
                AgentValue::Text(text) => Some(text.clone()),
                AgentValue::List(_) => None,
            }
        };
        self.load(|at, name| drafted(name).or_else(|| saved.get(at).filter(|_| item).cloned()), window, cx);
        (self.open, self.waiting) = (item, false);
        self.dirty = fill.filled();
        self.fill = Some(fill);
    }

    /// Save, as far as a made-up form can. With `fails` nothing is written and the fill stays. Says of each secret
    /// whether the stored one was dropped.
    fn save(&mut self, fails: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<bool> {
        if self.waiting {
            return vec![false; SECRETS.len()];
        }
        let typed = self.secrets.each_ref().map(|secret| !secret.read(cx).value().is_empty());
        let dropped = typed.map(|typed| self.drops_secret(typed, cx));
        if fails {
            return dropped.into();
        }
        if self.open {
            self.saved = FIELDS.iter().map(|field| self.holds(field.0, cx).map_or_else(String::new, |value| text(&value))).collect();
            self.stored = std::array::from_fn(|at| typed[at] || (self.stored[at] && !dropped[at]));
            self.open_item(window, cx);
        }
        (self.fill, self.dirty) = (None, false);
        self.said = Some(if dropped.contains(&true) { SAVED_WITHOUT } else { SAVED });
        cx.notify();
        dropped.into()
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
        if request.target.get("id").is_some_and(|id| id != ITEM) || !takable(&request.draft) {
            return;
        }
        self.said = None;
        if request.load == AgentLoad::OnClick && !request.target.is_empty() {
            // Nothing is opened before the click; the draft waits.
            self.load(|_, _| None, window, cx);
            (self.open, self.waiting, self.dirty) = (false, true, fill.filled());
            self.fill = Some(fill);
        } else {
            self.put_in(fill, window, cx);
        }
        cx.notify();
    }

    fn holds(&self, field: &str, cx: &App) -> Option<FieldValue> {
        // Nothing is in the form before an item is opened or a draft is put into it.
        if self.waiting || (!self.open && self.fill.is_none()) {
            return None;
        }
        Some(normal(field, &self.value(field, cx)?).into())
    }

    fn secrets(&self, request: &AgentRequest, cx: &App) -> Vec<SecretState> {
        let item = request.target.get("id").is_some_and(|id| id == ITEM);
        let state = |(stored, secret): (bool, &Entity<InputState>)| SecretState {
            stored: stored && item,
            typed: !secret.read(cx).value().is_empty(),
        };
        self.stored.into_iter().zip(&self.secrets).map(state).collect()
    }

    fn holds_unsaved(&self, _: &AgentRequest, _: &App) -> bool {
        self.dirty
    }

    fn showing<'a>(&'a self, _: &'a App) -> Option<&'a AgentFill> {
        self.fill.as_ref()
    }

    fn saved(&self, request: &AgentRequest, field: &str, _: &App) -> Option<FieldValue> {
        request.target.get("id").filter(|id| *id == ITEM)?;
        let at = FIELDS.iter().position(|each| each.0 == field)?;
        self.saved.get(at).cloned().map(FieldValue::Text)
    }

    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.fill, self.said) = (None, None);
        (self.open, self.waiting, self.dirty) = (false, false, false);
        // The saved item is read again from the vault after the unlock.
        self.saved = FIELDS.map(|field| field.4.to_owned()).into();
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
        let form = v_flex().w_full().max_w(px(440.0)).gap_3().p_3().children(fields).children(secrets).child(actions);
        // The whole of the slot's body, so that the form scrolls in what the frames above it leave.
        div().id("demo-form").size_full().overflow_y_scrollbar().child(v_flex().w_full().items_center().child(form))
    }
}

#[cfg(test)]
#[path = "agent_demo_tests.rs"]
mod tests;
