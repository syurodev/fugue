//! The check on a screen built as a module may build it: the view registered for the slot, a child entity that holds
//! the form and saves from its own update, and a read to wait for before the form can be filled, which may refuse.

use std::collections::BTreeMap;

use fugue_hostlink::{AgentFieldRole, AgentRequest, AgentValue};
use gpui::{App, AppContext as _, Context, Entity, Subscription, TestAppContext, Window};

use super::*;
use crate::agent_screen::SecretState;
use crate::grid_types::SlotKind;

fn item() -> BTreeMap<String, String> {
    [("id".to_owned(), "1".to_owned())].into()
}

fn record() -> BTreeMap<String, String> {
    [("host", "db"), ("name", "Acme"), ("port", "5432")].map(|(field, value)| (field.to_owned(), value.to_owned())).into()
}

/// The child: it has the fill, what its inputs hold and the saved record. It knows nothing of its parent.
#[derive(Default)]
struct Form {
    fill: Option<AgentFill>,
    values: BTreeMap<String, String>,
    saved: BTreeMap<String, String>,
    typed: [bool; 2],
    unsaved: bool,
}

impl Form {
    fn holds(&self, field: &str) -> Option<FieldValue> {
        self.values.get(field).map(|value| value.as_str().into())
    }

    fn saved_value(&self, field: &str) -> Option<FieldValue> {
        self.saved.get(field).map(|value| value.as_str().into())
    }

    fn show(&mut self, fill: AgentFill, cx: &mut Context<Self>) {
        // Before the read: the saved item, or nothing, never the earlier draft.
        let known = fill.request().target == item();
        self.values = if known { self.saved.clone() } else { BTreeMap::new() };
        (self.typed, self.unsaved) = ([false; 2], false);
        self.fill = Some(fill);
        cx.spawn(async move |this, cx| {
            this.update(cx, |this, cx| this.read_done(cx)).ok();
        })
        .detach();
        cx.notify();
    }

    fn read_done(&mut self, cx: &mut Context<Self>) {
        let Some(fill) = &mut self.fill else { return };
        let request = fill.request().clone();
        let draft: Vec<(String, String)> = request
            .draft
            .iter()
            .filter_map(|field| match &field.value {
                AgentValue::Text(text) => Some((field.name.clone(), text.clone())),
                AgentValue::List(_) => None,
            })
            .collect();
        if request.target != item() || draft.iter().any(|(field, value)| field == "port" && value.parse::<u16>().is_err()) {
            fill.refuse();
        } else {
            self.unsaved = !draft.is_empty();
            self.values.extend(draft);
        }
        cx.notify();
    }

    fn edit(&mut self, field: &str, value: &str, cx: &mut Context<Self>) {
        self.values.insert(field.to_owned(), value.to_owned());
        if let Some(fill) = &mut self.fill {
            fill.edited(field);
        }
        self.unsaved = true;
        cx.notify();
    }

    /// What a click on the form's own button does: nothing of the parent is read.
    fn save(&mut self, fails: bool, cx: &mut Context<Self>) -> Vec<bool> {
        let dropped = self.typed.map(|typed| {
            let fill = self.fill.as_ref();
            fill.is_some_and(|fill| fill.drops_secret(typed, |field| self.holds(field), |field| self.saved_value(field)))
        });
        if !fails {
            self.saved = self.values.clone();
            (self.fill, self.typed, self.unsaved) = (None, [false; 2], false);
        }
        cx.notify();
        dropped.into()
    }

    fn lock(&mut self, cx: &mut Context<Self>) {
        *self = Self { saved: record(), ..Self::default() };
        cx.notify();
    }
}

/// The registered view: it passes everything on to its form, and notifies when the form does.
struct Outer {
    form: Entity<Form>,
    _watch: Subscription,
}

impl AgentScreen for Outer {
    const IDS: &'static [&'static str] = &["pair.editor"];
    const SLOT: SlotKind = SlotKind::Accounts;

    fn show(&mut self, fill: AgentFill, _: &mut Window, cx: &mut Context<Self>) {
        self.form.update(cx, |form, cx| form.show(fill, cx));
    }

    fn holds(&self, field: &str, cx: &App) -> Option<FieldValue> {
        self.form.read(cx).holds(field)
    }

    fn secrets(&self, request: &AgentRequest, cx: &App) -> Vec<SecretState> {
        let stored = request.target == item();
        self.form.read(cx).typed.map(|typed| SecretState { stored, typed }).into()
    }

    fn holds_unsaved(&self, _: &AgentRequest, cx: &App) -> bool {
        let form = self.form.read(cx);
        form.unsaved || form.typed.contains(&true)
    }

    fn showing<'a>(&'a self, cx: &'a App) -> Option<&'a AgentFill> {
        self.form.read(cx).fill.as_ref()
    }

    fn saved(&self, request: &AgentRequest, field: &str, cx: &App) -> Option<FieldValue> {
        (request.target == item()).then(|| self.form.read(cx).saved_value(field))?
    }

    fn lock(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.form.update(cx, |form, cx| form.lock(cx));
    }
}

#[gpui::test]
fn a_child_form_that_reads_before_it_fills_keeps_the_contract_and_saves_from_its_own_update(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let view = cx.new(|cx| {
        let form = cx.new(|_| Form { saved: record(), ..Form::default() });
        let _watch = cx.observe(&form, |_, _, cx| cx.notify());
        Outer { form, _watch }
    });
    let case: ScreenCase<Outer> = ScreenCase {
        screen: Outer::IDS[0],
        item: item(),
        deciding: vec![Deciding { field: "host", role: AgentFieldRole::Endpoint, sent: "evil", held: "evil" }],
        plain: ("name", "Acme staging"),
        untakable: ("port", "no number"),
        refused: [("id".to_owned(), "9".to_owned())].into(),
        edit: |outer, field, value, _, cx| outer.form.update(cx, |form, cx| form.edit(field, value, cx)),
        save: |outer, fails, _, cx| outer.form.update(cx, |form, cx| form.save(fails, cx)),
        settle: |cx| cx.run_until_parked(),
        resave: |outer, field, value, _, cx| {
            outer.form.update(cx, |form, cx| {
                form.saved.insert(field.to_owned(), value.to_owned());
                cx.notify();
            })
        },
        type_secret: |outer, at, _, cx| {
            outer.form.update(cx, |form, cx| {
                form.typed[at] = true;
                cx.notify();
            })
        },
    };
    agent_screen_contract(&view, &case, cx);
}
