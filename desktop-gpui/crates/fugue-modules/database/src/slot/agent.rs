//! The connection form as a screen an agent can open and fill (FUG-520), the first real one: `database.connection`.
//!
//! What to keep:
//! - Nothing is saved, tested or dialled for a request, and no server is read: the list and the SSH choices come from
//!   the Fugue host.
//! - A fill is checked whole before the page changes, and always goes into a new form, so never over an earlier draft.
//! - A record that is not read yet, and the SSH choices for a fill that names one (read anew), are waited for on the
//!   start page, which holds nothing.

use fugue_store::{
    AgentFill, AgentRequest, AgentScreen, AgentValue, DbConnection, DbSshChoice, DbStatus, DbWithheld, FieldValue, SecretState, SlotKind,
};
use gpui::{App, Context, Subscription, Window};

use super::{DatabaseSlot, Page};
use crate::agent::{field, fill_over, value_of, SCREEN};
use crate::draft::Draft;
use crate::fields::Field;
use crate::secret_state::Lost;

/// A fill whose form is not there: a read it needs is on its way, or it turned out to be one that cannot be taken.
pub(super) struct Waiting {
    fill: AgentFill,
    _reads: Subscription,
}

enum Ready {
    /// The saved record, or nothing for a new connection.
    Now(Option<Box<DbConnection>>),
    Wait,
    Never,
}

/// The id of the saved connection a request is about; `None` for a new one.
fn item(request: &AgentRequest) -> Option<&str> {
    request.target.get("id").map(String::as_str)
}

impl DatabaseSlot {
    /// Whether the request is of a kind this screen takes, for the workspace the slot shows.
    fn takes(&self, request: &AgentRequest) -> bool {
        let target = request.target.iter().all(|(key, value)| key == "id" && !value.is_empty());
        let open = request.screen == SCREEN && request.action.is_none() && request.result_id.is_none() && request.view.is_none();
        open && target && !self.locked && !self.workspace.0.is_empty() && self.workspace.0 == request.workspace_id
    }

    fn choices<'a>(&self, workspace: &str, cx: &'a App) -> Option<&'a [DbSshChoice]> {
        let read = self.store.read(cx).state().ssh_choices(workspace)?;
        read.value().map(Vec::as_slice)
    }

    /// Whether the fill names an SSH configuration, which only the list of them can resolve.
    fn names_ssh(request: &AgentRequest) -> bool {
        let named = |value: &AgentValue| matches!(value, AgentValue::Text(name) if !name.is_empty());
        request.draft.iter().any(|drafted| field(&drafted.name) == Some(Field::SshConfig) && named(&drafted.value))
    }

    fn ready(&self, request: &AgentRequest, cx: &App) -> Ready {
        let state = self.store.read(cx).state();
        let workspace = &request.workspace_id;
        match state.withheld(workspace) {
            Some(DbWithheld::Loading) => return Ready::Wait,
            Some(_) => return Ready::Never,
            None => {}
        }
        let record = match item(request) {
            None => None,
            Some(id) => match state.detailed(workspace, id) {
                Some(record) => Some(Box::new(record.clone())),
                None if state.is_deleted(workspace, id) => return Ready::Never,
                None => match state.list_status(workspace) {
                    DbStatus::NotRead | DbStatus::Loading => return Ready::Wait,
                    _ => return Ready::Never,
                },
            },
        };
        if Self::names_ssh(request) {
            match state.ssh_choices(workspace).map(|read| read.status()) {
                Some(DbStatus::Loaded) => {}
                Some(DbStatus::Failed(_)) => return Ready::Never,
                _ => return Ready::Wait,
            }
        }
        Ready::Now(record)
    }

    /// Asks the Fugue host for what a waiting fill needs and nobody has asked for.
    fn read_for(&self, request: &AgentRequest, cx: &mut Context<Self>) {
        let workspace = request.workspace_id.clone();
        let state = self.store.read(cx).state();
        let list = *state.list_status(&workspace) == DbStatus::NotRead;
        let ssh = Self::names_ssh(request) && state.ssh_choices(&workspace).is_none_or(|read| *read.status() == DbStatus::NotRead);
        self.store.update(cx, |store, cx| {
            if list {
                store.read_list(&workspace, cx);
            }
            if ssh {
                store.read_ssh_choices(&workspace, cx);
            }
        });
    }

    /// Makes the form of the fill over `record` and shows it. The fill comes back, and nothing has changed, when the
    /// form cannot take all of it.
    fn put(
        &mut self,
        record: Option<DbConnection>,
        fill: AgentFill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Box<AgentFill>> {
        let workspace = self.workspace.clone();
        let base = record.as_ref().map_or_else(|| Draft::new(&workspace.0), Draft::of);
        let Some(made) = fill_over(&base, &fill.request().draft, self.choices(&workspace.0, cx)) else { return Err(Box::new(fill)) };
        // The keyboard is not taken. Where it was in the form that goes, it stays in the slot.
        let had = self.focus.contains_focused(window, cx);
        if let Page::Form(old) = &self.page {
            old.clone().update(cx, |form, cx| form.put_away(window, cx));
        }
        self.failure = None;
        let form = self.mount(workspace, record, window, cx);
        form.update(cx, |form, cx| form.put_fill(made, fill, window, cx));
        if had {
            window.focus(&self.focus, cx);
        }
        cx.notify();
        Ok(())
    }

    fn wait(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        // Emptied meanwhile: an earlier draft would stand under a fill that does not know its fields.
        if let Page::Form(old) = &self.page {
            old.clone().update(cx, |form, cx| form.put_away(window, cx));
        }
        self.show(Page::Start, false, window, cx);
        let reads = cx.observe_in(&self.store, window, Self::waited);
        let request = fill.request().clone();
        self.waiting = Some(Waiting { fill, _reads: reads });
        self.read_for(&request, cx);
        cx.notify();
    }

    fn waited(&mut self, _: gpui::Entity<fugue_store::DatabaseStore>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(waiting) = self.waiting.as_ref().filter(|waiting| !waiting.fill.is_refused()) else { return };
        let record = match self.ready(waiting.fill.request(), cx) {
            Ready::Wait => return,
            Ready::Now(record) => Some(record),
            Ready::Never => None,
        };
        let Some(Waiting { mut fill, _reads: reads }) = self.waiting.take() else { return };
        if let Some(record) = record {
            match self.put(record.map(|held| *held), fill, window, cx) {
                Ok(()) => return,
                Err(refused) => fill = *refused,
            }
        }
        fill.refuse();
        self.waiting = Some(Waiting { fill, _reads: reads });
        cx.notify();
    }

    pub(crate) fn form_shown(&self) -> Option<&gpui::Entity<crate::form::Form>> {
        match &self.page {
            Page::Form(form) => Some(form),
            Page::Start | Page::Tables(_) => None,
        }
    }

    fn record<'a>(&self, workspace: &str, id: &str, cx: &'a App) -> Option<&'a DbConnection> {
        self.store.read(cx).state().detailed(workspace, id)
    }
}

impl AgentScreen for DatabaseSlot {
    const IDS: &'static [&'static str] = &[SCREEN];
    const SLOT: SlotKind = SlotKind::Database;

    fn show(&mut self, fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes(fill.request()) {
            return;
        }
        // The name of a configuration decides where the secret goes: one may have been added or renamed since the
        // list was read, so it is judged by a new one.
        if Self::names_ssh(fill.request()) {
            let workspace = fill.request().workspace_id.clone();
            self.store.update(cx, |store, cx| store.read_ssh_choices(&workspace, cx));
        }
        match self.ready(fill.request(), cx) {
            // A fill the form cannot take is dropped here, with nothing changed.
            Ready::Now(record) => drop(self.put(record.map(|held| *held), fill, window, cx)),
            Ready::Wait => self.wait(fill, window, cx),
            Ready::Never => {}
        }
    }

    fn holds(&self, name: &str, cx: &App) -> Option<FieldValue> {
        self.form_shown()?.read(cx).holds(name, cx)
    }

    fn secrets(&self, request: &AgentRequest, cx: &App) -> Vec<SecretState> {
        let id = item(request);
        let of_form = self.form_shown().map(|form| form.read(cx));
        let shown = of_form.filter(|form| form.workspace().0 == request.workspace_id && form.connection_id() == id.unwrap_or_default());
        if let Some(form) = shown {
            return form.secret_states(cx);
        }
        let record = id.and_then(|id| self.record(&request.workspace_id, id, cx));
        let stored = |has: Option<bool>| SecretState { stored: has.unwrap_or(id.is_some()), typed: false };
        vec![stored(record.map(|record| record.has_password)), stored(record.map(|record| record.has_key_password))]
    }

    fn holds_unsaved(&self, _: &AgentRequest, cx: &App) -> bool {
        let waiting = self.waiting.as_ref().is_some_and(|waiting| waiting.fill.filled() && !waiting.fill.is_refused());
        waiting || self.form_shown().map(|form| form.read(cx)).is_some_and(|form| form.has_work(cx) || form.is_deleting())
    }

    /// A slot that is closed, with no tree beside it, opens on the person's own workspace as a press does.
    fn elsewhere(&self, request: &AgentRequest, _: &App) -> bool {
        let on_screen = self.open || self.listed_beside;
        on_screen && !self.workspace.0.is_empty() && self.workspace.0 != request.workspace_id
    }

    fn showing<'a>(&'a self, cx: &'a App) -> Option<&'a AgentFill> {
        let waiting = self.waiting.as_ref().map(|waiting| &waiting.fill);
        waiting.or_else(|| self.form_shown()?.read(cx).fill())
    }

    fn saved(&self, request: &AgentRequest, name: &str, cx: &App) -> Option<FieldValue> {
        let record = self.record(&request.workspace_id, item(request)?, cx)?;
        value_of(&Draft::of(record), self.choices(&request.workspace_id, cx), field(name)?).map(FieldValue::from)
    }

    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.waiting, self.leaving, self.failure) = (None, None, None);
        if let Some(form) = self.form_shown().cloned() {
            // A page an agent had its hand in goes, unless the user changed a setting and nothing of the agent's is
            // left unsaved: then it is kept as a form of the tree is. The secrets go either way.
            let state = form.read(cx);
            let filled = state.holds_draft() || state.held_a_fill() && !state.changed_settings();
            form.update(cx, |form, cx| match filled {
                true => form.put_away(window, cx),
                false => {
                    form.forget_secrets(Lost::Locked, window, cx);
                    form.end_fill(cx);
                }
            });
            // Nothing of a request stays in an input.
            if filled {
                self.page = Page::Start;
                self.form_events.clear();
            }
        }
        cx.notify();
    }
}
