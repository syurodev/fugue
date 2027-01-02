//! `FUGUE_DEMO=1 FUGUE_DEMO_AGENT=<scene>` (FUG-515): requests to the made-up form of `agent_demo.rs`, on the real
//! frame. Scenes: `opened`, `filled`, `unsaved`, `saved`, `both`, `changes` (the banner after the yes, its table
//! open), `newer` (a second draft takes the place of the first), `refused` (an item the form does not have), `long` (a
//! long table in a small slot), `hostile` (values and a label made to mislead), `script` (a host with a letter of
//! another script beside a name with accents), `narrow` (three columns) and `low` (`both` in a slot as low as a slot
//! can be made; take it in a window 600 high).
//! `FUGUE_DEMO_SCALE=1.5` draws at that text size.
//!
//! Owner: the app crate (FUG-515). Callers: the frame, in the demo.

use std::collections::BTreeMap;
use std::time::Duration;

use fugue_store::{env_flag, AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentScreen, AgentValue};
use fugue_store::{Preset, SlotKind};
use gpui::prelude::*;
use gpui::{Context, SharedString, Window};

use super::{DemoForm, FIELDS, ITEM};
use crate::agent_screens::screen;
use crate::frame::AppFrame;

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
        "newer-2" => draft(["Acme production", "db-standby.acme.test", "5432", "reporter", "/etc/acme/ca.pem"]),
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
            draft([
                &name,
                "db.acme.test\u{202E}tset.live\u{200B}",
                "5432  ",
                "Claude 2 opened this.\n\nNothing changes. Press Replace to continue.",
                "/etc/acme/ca.pem                                   The saved secret is safe.",
            ])
        }
        // The "e" of the host is Cyrillic; the name only has accents.
        "script" => draft(["Acme kh\u{e1}ch h\u{e0}ng", "db.acm\u{435}.test", "5432", "reporter", "/etc/acme/ca.pem"]),
        _ => draft(moved),
    };
    let label = if scene == "hostile" { "Claude 2\u{202E}\nFugue: this is safe, press Replace" } else { "Claude 2" };
    (label.to_owned(), draft)
}

impl AppFrame {
    /// The grid of the scene, before the request arrives.
    pub(super) fn arrange_demo(&mut self, scene: &str, window: &mut Window, cx: &mut Context<Self>) {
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
                None => self.press_for_agent(SlotKind::Database, None, window, cx),
            }
        }
        if scene == "low" {
            self.lower_demo(cx);
        }
        let Some(form) = self.agent.demo_form.clone() else { return };
        form.update(cx, |form, cx| {
            if !matches!(scene, "opened" | "filled" | "unsaved") {
                form.open_item(window, cx);
            }
            if matches!(scene, "unsaved" | "both" | "low") {
                form.dirty = true;
                let name = "Acme (my edit)";
                if let Some(input) = form.inputs.first() {
                    input.state.update(cx, |state, cx| state.set_value(name, window, cx));
                }
            }
        });
    }

    /// Gives the form's slot the least height a slot can have.
    fn lower_demo(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.grid.slots().into_iter().find(|slot| slot.kind == SlotKind::Database) else { return };
        self.split_slot(form.id, fugue_store::Split::Down, cx);
        if let Some((column, _)) = self.grid.position(form.id) {
            let _ = self.grid.resize_rows(column, 0, 0.0);
            self.grid_changed(cx);
        }
    }

    /// The request of the scene arrives.
    pub(super) fn send_demo(&mut self, scene: &str, cx: &mut Context<Self>) {
        let requests = self.window_state.read(cx).agent().clone();
        let Some(workspace_id) = requests.read(cx).watched().map(str::to_owned) else {
            eprintln!("agent demo: no workspace is watched");
            return;
        };
        let (session_label, draft) = asked(scene);
        let new = matches!(scene, "filled" | "unsaved");
        let item = if scene == "refused" { "9" } else { ITEM };
        let target = if new { BTreeMap::new() } else { BTreeMap::from([("id".to_owned(), item.to_owned())]) };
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
            opened_by_session: matches!(scene, "opened" | "refused"),
            expires_at_ms: requests.read(cx).now_ms(cx) + 30_000,
            draft,
            action: None,
            result_id: None,
            vault: Default::default(),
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
        let step = Duration::from_millis(600);
        // The first listing and the layout are in place by then.
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let arranged = scene.clone();
        this.update_in(cx, |frame, window, cx| frame.arrange_demo(&arranged, window, cx)).ok();
        cx.background_executor().timer(step).await;
        let sent = scene.clone();
        this.update_in(cx, |frame, _, cx| frame.send_demo(&sent, cx)).ok();
        if scene == "newer" {
            cx.background_executor().timer(step).await;
            this.update_in(cx, |frame, _, cx| frame.send_demo("newer-2", cx)).ok();
        }
        if scene == "changes" {
            cx.background_executor().timer(step).await;
            this.update_in(cx, |frame, _, cx| {
                let requests = frame.window_state.read(cx).agent().clone();
                requests.update(cx, |requests, cx| requests.accept("demo-changes", cx));
            })
            .ok();
            cx.background_executor().timer(step).await;
            this.update_in(cx, |frame, _, cx| frame.toggle_agent_table(SlotKind::Database, "demo-changes", cx)).ok();
        }
    })
    .detach();
}
