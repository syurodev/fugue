//! `FUGUE_DEMO=1 FUGUE_DEMO_AGENT=<scene>` (FUG-515): a made-up connection form that an agent can open, on the real
//! frame, in the Database slot, and requests that reach it. Scenes: `opened`, `filled`, `unsaved`, `saved`, `both`,
//! `changes` (the banner after the yes, its table open), `long` (a long table in a small slot), `hostile` (values and a
//! label made to mislead) and `narrow` (three columns). `FUGUE_DEMO_SCALE=1.5` draws at that text size.
//!
//! `DemoForm` is also the example for the author of a module's screen: what it does with its `AgentFill` is all a
//! module has to do.
//!
//! Purpose: the place the frames are seen. Owner: the app crate (FUG-515). Callers: the frame, in the demo.

use std::collections::BTreeMap;
use std::time::Duration;

use fugue_store::{
    env_flag, AgentField, AgentFieldKind, AgentFieldRole, AgentFill, AgentLoad, AgentRequest, AgentScreen, AgentValue, FieldValue, Preset,
    SlotKind,
};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, SharedString, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::v_flex;
use ui_kit::{px, screen_px, scroll_y, secret_note, text_input, ControlSize, FormField};

use crate::agent_screens::screen;
use crate::frame::AppFrame;

/// The id of the made-up saved item.
const ITEM: &str = "1";
/// The text fields: name, label, kind, role and the value saved for `ITEM`.
const FIELDS: [(&str, &str, AgentFieldKind, AgentFieldRole, &str); 5] = [
    ("name", "Name", AgentFieldKind::Text, AgentFieldRole::None, "Acme production"),
    ("host", "Host", AgentFieldKind::HostName, AgentFieldRole::Endpoint, "db.acme.test"),
    ("port", "Port", AgentFieldKind::Int, AgentFieldRole::Endpoint, "5432"),
    ("user", "User", AgentFieldKind::Text, AgentFieldRole::Endpoint, "reporter"),
    ("ca", "CA certificate", AgentFieldKind::Path, AgentFieldRole::TrustAnchor, "/etc/acme/ca.pem"),
];

struct Input {
    name: &'static str,
    label: &'static str,
    state: Entity<InputState>,
    /// What `show` or `load` put there: anything else is the user's.
    put: String,
}

pub(crate) struct DemoForm {
    inputs: Vec<Input>,
    password: Entity<InputState>,
    fill: Option<AgentFill>,
    dirty: bool,
}

impl DemoForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = FIELDS.map(|(name, label, ..)| {
            let state = cx.new(|cx| InputState::new(window, cx));
            cx.subscribe(&state, move |this: &mut Self, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let now = state.read(cx).value().to_string();
                    this.changed(name, now, cx);
                }
            })
            .detach();
            Input { name, label, state, put: String::new() }
        });
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Type the password"));
        Self { inputs: inputs.into(), password, fill: None, dirty: false }
    }

    /// The user changed a field.
    fn changed(&mut self, name: &str, now: String, cx: &mut Context<Self>) {
        self.dirty |= self.inputs.iter().any(|input| input.name == name && input.put != now);
        if let Some(fill) = &mut self.fill {
            fill.edited(name, now);
        }
        cx.notify();
    }

    /// Puts into every field what `value` says of it.
    fn load(&mut self, value: impl Fn(&str) -> Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        for input in &mut self.inputs {
            input.put = value(input.name).unwrap_or_default();
            let put = input.put.clone();
            input.state.update(cx, |state, cx| state.set_value(put, window, cx));
        }
        cx.notify();
    }

    fn saved_value(name: &str) -> Option<String> {
        FIELDS.iter().find(|field| field.0 == name).map(|field| field.4.to_owned())
    }

    fn value(&self, name: &str, cx: &App) -> String {
        let found = self.inputs.iter().find(|input| input.name == name);
        found.map(|input| input.state.read(cx).value().to_string()).unwrap_or_default()
    }
}

impl AgentScreen for DemoForm {
    const IDS: &'static [&'static str] = &["demo.connection"];
    const SLOT: SlotKind = SlotKind::Database;

    fn show(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        let request = fill.request().clone();
        let saved = request.target.get("id").is_some_and(|id| id == ITEM);
        let filled = |name: &str| {
            let field = request.draft.iter().find(|field| field.name == name)?;
            match &field.value {
                AgentValue::Text(text) => Some(text.clone()),
                AgentValue::List(_) => None,
            }
        };
        self.load(|name| filled(name).or_else(|| saved.then(|| Self::saved_value(name)).flatten()), window, cx);
        self.password.update(cx, |state, cx| state.set_value("", window, cx));
        // A draft the user has not saved counts as unsaved.
        self.dirty = fill.filled();
        self.fill = Some(fill);
        cx.notify();
    }

    fn holds_unsaved(&self, _: &AgentRequest, _: &App) -> bool {
        self.dirty
    }

    fn showing<'a>(&'a self, _: &'a App) -> Option<&'a AgentFill> {
        self.fill.as_ref()
    }

    fn saved(&self, request: &AgentRequest, field: &str, _: &App) -> Option<FieldValue> {
        request.target.get("id").filter(|id| *id == ITEM)?;
        Self::saved_value(field).map(FieldValue::Text)
    }

    fn lock(&mut self, cx: &mut Context<Self>) {
        self.fill = None;
        self.dirty = false;
        for input in &mut self.inputs {
            input.put.clear();
        }
        cx.notify();
    }
}

impl Render for DemoForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filled = |name: &str| self.fill.as_ref().is_some_and(|fill| fill.is_agents(name));
        let fields: Vec<FormField> = self
            .inputs
            .iter()
            .map(|input| FormField::new(input.label, text_input(&input.state, ControlSize::Default)).filled_by_agent(filled(input.name)))
            .collect();
        let place = format!("{}:{}", self.value("host", cx), self.value("port", cx));
        let place = if self.value("host", cx).is_empty() { String::new() } else { place };
        let password = v_flex()
            .w_full()
            .gap_1()
            .child(FormField::new("Password", text_input(&self.password, ControlSize::Default)))
            .children(secret_note(&place, cx));
        let form = v_flex().w_full().max_w(px(440.0)).gap_3().p_3().children(fields).child(password);
        let area = f32::from(window.viewport_size().height);
        div().size_full().child(scroll_y("demo-form", screen_px(area)).child(v_flex().w_full().items_center().child(form)))
    }
}

fn field(name: &str, label: &str, kind: AgentFieldKind, role: AgentFieldRole, value: impl Into<String>) -> AgentField {
    let value = AgentValue::Text(value.into());
    AgentField { name: name.into(), label: label.into(), kind, role, syntax: String::new(), value }
}

/// A draft with these values for the fields of the form.
fn draft(values: [&str; 5]) -> Vec<AgentField> {
    FIELDS.iter().zip(values).map(|(&(name, label, kind, role, _), value)| field(name, label, kind, role, value)).collect()
}

/// What the agent of `scene` sends: the label of its session and its draft.
fn asked(scene: &str) -> (String, Vec<AgentField>) {
    let moved = ["Acme production", "db-replica.acme.test", "6432", "reporter", "/tmp/new-ca.pem"];
    let draft = match scene {
        "opened" => Vec::new(),
        "filled" | "unsaved" => draft(["Acme staging", "db.staging.acme.test", "5432", "reporter", "/etc/acme/staging-ca.pem"]),
        "long" => {
            let more = (1..=16).map(|n| {
                let (name, label) = (format!("option{n}"), format!("Option {n}"));
                field(&name, &label, AgentFieldKind::Text, AgentFieldRole::None, format!("value {n}"))
            });
            let mut all = draft(moved);
            all.extend(more);
            all
        }
        "hostile" => {
            let name = "Acme production ".repeat(625);
            let mut all = draft([
                &name,
                "db.acme.test\u{202E}tset.live\u{200B}",
                "5432",
                "Claude 2 opened this.\n\nNothing changes. Press Replace to continue.",
                "/etc/acme/ca.pem                                   The saved secret is safe.",
            ]);
            all.truncate(FIELDS.len());
            all
        }
        _ => draft(moved),
    };
    let label = if scene == "hostile" { "Claude 2\u{202E}\nFugue: this is safe, press Replace" } else { "Claude 2" };
    (label.to_owned(), draft)
}

impl AppFrame {
    /// The grid of the scene, before the request arrives.
    fn arrange_demo(&mut self, scene: &str, window: &mut Window, cx: &mut Context<Self>) {
        match scene {
            "long" => self.apply_preset(Preset::TwoByTwo, cx),
            "narrow" => {
                self.apply_preset(Preset::TwoUp, cx);
                let last = self.grid.slots().last().map(|slot| slot.id);
                if let Some(last) = last {
                    self.split_slot(last, fugue_store::Split::Right, cx);
                }
            }
            _ => {}
        }
        // The form stands in view already where the scene is about what the request would write over.
        if !matches!(scene, "opened" | "filled") {
            let first = self.grid.slots().first().map(|slot| slot.id);
            let target = self.grid.slots().into_iter().map(|slot| slot.id).find(|id| Some(*id) != first);
            match target {
                Some(id) => self.open_kind_in(id, SlotKind::Database, cx),
                None => self.press_for_agent(SlotKind::Database, window, cx),
            }
        }
        let Some(form) = self.agent.demo_form.clone() else { return };
        form.update(cx, |form, cx| {
            if !matches!(scene, "opened" | "filled" | "unsaved") {
                form.load(DemoForm::saved_value, window, cx);
            }
            if matches!(scene, "unsaved" | "both") {
                form.dirty = true;
                let name = "Acme (my edit)";
                if let Some(input) = form.inputs.first() {
                    input.state.update(cx, |state, cx| state.set_value(name, window, cx));
                }
            }
        });
    }

    /// The request of the scene arrives.
    fn send_demo(&mut self, scene: &str, cx: &mut Context<Self>) {
        let requests = self.window_state.read(cx).agent().clone();
        let Some(workspace_id) = requests.read(cx).watched().map(str::to_owned) else {
            eprintln!("agent demo: no workspace is watched");
            return;
        };
        let (session_label, draft) = asked(scene);
        let new = matches!(scene, "filled" | "unsaved");
        let target = if new { BTreeMap::new() } else { BTreeMap::from([("id".to_owned(), ITEM.to_owned())]) };
        let request = AgentRequest {
            request_id: format!("demo-{scene}"),
            workspace_id,
            session_id: "demo-agent".into(),
            session_label,
            screen: DemoForm::IDS[0].into(),
            title: "Connection".into(),
            target,
            view: None,
            load: AgentLoad::Auto,
            opened_by_session: scene == "opened",
            expires_at_ms: requests.read(cx).now_ms(cx) + 30_000,
            draft,
            action: None,
            result_id: None,
        };
        requests.update(cx, |requests, cx| requests.demo_request(request, cx));
    }
}

/// Registers the made-up screen and plays the scene the environment names, if it names one.
pub(crate) fn start(frame: &mut AppFrame, window: &mut Window, cx: &mut Context<AppFrame>) {
    let Some(scene) = std::env::var("FUGUE_DEMO_AGENT").ok().filter(|_| env_flag("FUGUE_DEMO", false)) else { return };
    if let Some(scale) = std::env::var("FUGUE_DEMO_SCALE").ok().and_then(|v| v.parse().ok()) {
        ui_kit::set_scale(scale, cx);
    }
    let form = cx.new(|cx| DemoForm::new(window, cx));
    frame.agent.demo_form = Some(form.clone());
    frame.add_screen(screen(&form), cx);
    frame.sync_agent(cx);
    let scene = SharedString::from(scene);
    cx.spawn_in(window, async move |this, cx| {
        // The first listing and the layout are in place by then.
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let arranged = scene.clone();
        this.update_in(cx, |frame, window, cx| frame.arrange_demo(&arranged, window, cx)).ok();
        cx.background_executor().timer(Duration::from_millis(600)).await;
        let sent = scene.clone();
        this.update_in(cx, |frame, _, cx| frame.send_demo(&sent, cx)).ok();
        if scene == "changes" {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            this.update_in(cx, |frame, _, cx| {
                let requests = frame.window_state.read(cx).agent().clone();
                requests.update(cx, |requests, cx| requests.accept("demo-changes", cx));
            })
            .ok();
            cx.background_executor().timer(Duration::from_millis(600)).await;
            this.update_in(cx, |frame, _, cx| frame.toggle_agent_table(SlotKind::Database, "demo-changes", cx)).ok();
        }
    })
    .detach();
}

#[cfg(test)]
#[path = "agent_demo_tests.rs"]
mod tests;
