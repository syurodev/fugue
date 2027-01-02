//! A form an agent opened or filled (FUG-520): its marks, the stored secrets a save or a test may not use any more,
//! and what the user confirms before the save. The rule for the secrets is `AgentFill`'s, asked with the form's values.

use fugue_store::{AgentFill, DbAuth, DbSaveMode, DbSecrets, DbSshChoice, FieldValue, SecretState};
use gpui::{App, Context, Window};

use super::Form;
use crate::agent::{derived_of, field as fillable, value_of, Made, FILLED};
use crate::draft::Draft;
use crate::fields::{Field, Tab};
use crate::secret_state::{SecretKind, SecretWords};

const NOT_USED: &str = "The stored password is not used after this change. Type it.";
const KEY_NOT_USED: &str = "The stored key password is not used after this change. Type it.";
pub(super) const CONFIRM_LABEL: &str = "The agent changed where this connects. Confirm the environment.";
const TYPE_TO_TEST: &str = "Type the password to test: the stored one is not sent after this change.";
const TYPE_KEY_TO_TEST: &str = "Type the key password to test: the stored one is not sent after this change.";
const TYPE_KEY_OR_SAVE: &str = "Type the key password to test, or save first if the key has none.";

#[derive(Default)]
pub(super) struct Agent {
    /// Until a save has succeeded.
    fill: Option<AgentFill>,
    /// The environment label was picked since the fill.
    pub(super) label_confirmed: bool,
    /// The form has held a fill: the window hears of every later change of it, also of the save that ends the fill.
    held_one: bool,
    /// Whether the password and the key password the host stored are not used, as of the last change.
    pub(super) dropped: (bool, bool),
    /// Whether the fill has moved where they go, typed or not: then there is nothing to choose about a stored one.
    pub(super) moved: (bool, bool),
}

impl Agent {
    /// The save succeeded: what is in the form is the saved record now.
    pub(super) fn saved(&mut self) {
        self.fill = None;
    }
}

impl Form {
    /// Puts a fill into a form that holds the saved record or nothing yet. `made` was checked to be what the fill
    /// asks for.
    pub(crate) fn put_fill(&mut self, made: Made, mut fill: AgentFill, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.draft, made.draft);
        for derived in made.derived {
            fill.derive(derived.field.name(), derived.label, derived.role, derived.value);
        }
        self.agent = Agent { fill: Some(fill), held_one: true, ..Agent::default() };
        self.sync_inputs(Some(&before), window, cx);
        // It opens where the first filled field is, in the order the form shows them; the keyboard stays where it is.
        let order = [
            Field::Name,
            Field::Engine,
            Field::Host,
            Field::Port,
            Field::User,
            Field::Database,
            Field::Comment,
            Field::SshConfig,
            Field::SslMode,
            Field::CaPath,
            Field::CertPath,
            Field::KeyPath,
        ];
        if let Some(first) = order.into_iter().find(|field| self.marked(*field)) {
            self.show_tab(first.tab(), cx);
            self.wanted = Some(first);
            self.reveal.set(true);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// The request is over for this form: its banner and marks go, what is in the fields stays.
    pub(crate) fn end_fill(&mut self, cx: &mut Context<Self>) {
        self.agent.fill = None;
        self.refresh(cx);
        cx.notify();
    }

    pub(crate) fn fill(&self) -> Option<&AgentFill> {
        self.agent.fill.as_ref()
    }

    /// Whether the form has held an agent's fill, saved since or not.
    pub(crate) fn held_a_fill(&self) -> bool {
        self.agent.held_one
    }

    /// A draft of an agent that is not saved counts as unsaved work, also when it says what is saved.
    pub(crate) fn holds_draft(&self) -> bool {
        self.agent.fill.as_ref().is_some_and(AgentFill::filled)
    }

    fn choices<'a>(&self, cx: &'a App) -> Option<&'a [DbSshChoice]> {
        let read = self.store.read(cx).state().ssh_choices(&self.workspace.0)?;
        read.value().map(Vec::as_slice)
    }

    /// What the form holds in the field an agent names, in the shape it is saved in.
    pub(crate) fn holds(&self, name: &str, cx: &App) -> Option<FieldValue> {
        value_of(&self.draft, self.choices(cx), fillable(name)?).map(FieldValue::from)
    }

    /// The newest saved record of the form's connection, as a draft to compare with. Built once for a question.
    fn saved_draft(&self, cx: &App) -> Option<Draft> {
        self.store.read(cx).state().detailed(&self.workspace.0, &self.draft.id).map(Draft::of)
    }

    /// What `saved` holds in the field an agent names, as `holds` says it of the form.
    fn saved_value(&self, saved: Option<&Draft>, name: &str, cx: &App) -> Option<FieldValue> {
        value_of(saved?, self.choices(cx), fillable(name)?).map(FieldValue::from)
    }

    /// Lists a mode the form raised because the connection left this machine: it is marked and judged as the draft's.
    pub(super) fn tell_raised(&mut self) {
        if !std::mem::take(&mut self.draft.ssl_raised) {
            return;
        }
        let (Some(fill), Some(mode)) = (&mut self.agent.fill, derived_of(&self.draft, None, Field::SslMode)) else { return };
        fill.derive(mode.field.name(), mode.label, mode.role, mode.value);
    }

    pub(crate) fn secret_states(&self, cx: &App) -> Vec<SecretState> {
        let record = self.store.read(cx).state().detailed(&self.workspace.0, &self.draft.id);
        let stored = |has: Option<bool>| has.unwrap_or(self.draft.saved());
        vec![
            SecretState { stored: stored(record.map(|record| record.has_password)), typed: self.draft.password_typed },
            SecretState { stored: stored(record.map(|record| record.has_key_password)), typed: self.draft.key_password_typed },
        ]
    }

    /// Whether the stored password, and the stored key password, must not be used with what the form holds: the fill
    /// changed where they go and no new one is typed. Asked of the fill here, as the slot's own question would read
    /// this form while it is being updated.
    pub(super) fn drops(&self, typed: bool, key_typed: bool, cx: &App) -> (bool, bool) {
        let Some(fill) = &self.agent.fill else { return (false, false) };
        let saved = self.saved_draft(cx);
        let drops = |typed| fill.drops_secret(typed, |name| self.holds(name, cx), |name| self.saved_value(saved.as_ref(), name, cx));
        (drops(typed), drops(key_typed))
    }

    /// `drops` for what is typed now; the password of a pasted URL counts as typed.
    pub(super) fn drops_now(&self, cx: &App) -> (bool, bool) {
        self.drops(self.draft.password_typed || self.draft.held.is_some(), self.draft.key_password_typed, cx)
    }

    /// The draft's words for a secret, but where the fill takes the stored one away they say so: one line at the
    /// field, beside the banner's.
    pub(super) fn words_of(&self, kind: SecretKind) -> SecretWords {
        let (password, key) = self.agent.dropped;
        let (words, dropped, stored, not_used) = match kind {
            SecretKind::Password => {
                let stored = self.draft.has_password && !self.draft.clear_password;
                (self.draft.password_words(&self.base), password, stored, NOT_USED)
            }
            SecretKind::KeyPassword => {
                let stored = self.draft.has_key_password && !self.draft.clear_key_password;
                (self.draft.key_password_words(&self.base), key, stored, KEY_NOT_USED)
            }
        };
        match dropped && stored && words.error.is_none() {
            true => SecretWords { error: Some(not_used), help: None, dismiss: false },
            false => words,
        }
    }

    /// Why a test may not run: it would send a stored secret where the fill changed it to.
    pub(super) fn untestable(&self, secrets: &DbSecrets, cx: &App) -> Option<(Field, &'static str)> {
        let (password, key) = self.drops(secrets.password.is_some() || !secrets.pending_id.is_empty(), secrets.key_password.is_some(), cx);
        // Only a connection saved as kept for ever is known by its record to hold nothing: one kept until restart, or
        // never, may have a password handed over to the host, which a test would send.
        let stored = |has: bool| has || self.base.save_mode != DbSaveMode::Forever;
        if password && self.draft.sign_in == DbAuth::UserPassword && stored(self.draft.has_password) {
            return Some((Field::Password, TYPE_TO_TEST));
        }
        let why = if self.draft.has_key_password { TYPE_KEY_TO_TEST } else { TYPE_KEY_OR_SAVE };
        (key && self.draft.takes_key_password() && stored(self.draft.has_key_password)).then_some((Field::KeyPassword, why))
    }

    /// Whether the value of `field` is still the agent's.
    pub(super) fn marked(&self, field: Field) -> bool {
        self.agent.fill.as_ref().is_some_and(|fill| fill.is_agents(field.name()))
    }

    pub(super) fn marked_tab(&self, tab: Tab) -> bool {
        FILLED.into_iter().any(|field| field.tab() == tab && self.marked(field))
    }

    /// Whether the label of a saved connection is to be picked again: the fill changed where it connects.
    pub(super) fn needs_label(&self, cx: &App) -> bool {
        let Some(fill) = self.agent.fill.as_ref().filter(|fill| fill.saved_item() && !self.agent.label_confirmed) else { return false };
        let saved = self.saved_draft(cx);
        !fill.moved(|name| self.holds(name, cx), |name| self.saved_value(saved.as_ref(), name, cx)).is_empty()
    }

    /// The user changed the form: the marks go from `named` and from every field whose value changed with it.
    pub(super) fn user_changed(&mut self, before: &Draft, named: Option<Field>) {
        let Some(fill) = &mut self.agent.fill else { return };
        for field in FILLED {
            let moved = match field {
                Field::SshConfig => before.ssh_config_id != self.draft.ssh_config_id,
                field => value_of(before, None, field) != value_of(&self.draft, None, field),
            };
            if moved || named == Some(field) {
                fill.edited(field.name());
            }
        }
    }

    /// Where a secret would go by what the form holds now, while a fill is on the page.
    pub(super) fn secret_place(&self, cx: &App) -> Option<String> {
        self.agent.fill.as_ref()?;
        let (host, port) = (self.draft.host.trim(), self.draft.port.trim());
        if host.is_empty() {
            return None;
        }
        let tunnel = match value_of(&self.draft, self.choices(cx), Field::SshConfig) {
            Some(name) if name.is_empty() => String::new(),
            Some(name) => format!(" through the SSH configuration {name}"),
            None => " through an SSH configuration".to_owned(),
        };
        Some(format!("{host}:{port}{tunnel}"))
    }
}
