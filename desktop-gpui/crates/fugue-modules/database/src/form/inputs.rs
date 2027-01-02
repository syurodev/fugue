//! The fields of the form: creating them, what typing in each does to the draft, and the reading of the secret
//! ones.

use fugue_store::SecretText;
use gpui::prelude::*;
use gpui::{App, Context, Entity, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{SelectEvent, SelectState};
use ui_kit::{PathField, PathFieldEvent, PickKind};

use super::Form;
use crate::fields::{Edit, Field};
use crate::words::{ENV_PRESETS, SSL_MODES};

/// One row of a drop-down of the form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub value: String,
    pub label: SharedString,
}

impl SearchableListItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }
}

pub(super) type Choices = SelectState<Vec<Choice>>;

/// The environment drop-down's row for a label of one's own.
pub(super) const CUSTOM: &str = "custom";

/// Each path field's error and mark, and whether all are disabled.
pub(super) type PathsTold = ([(Option<&'static str>, bool); 3], bool);

pub(super) struct Inputs {
    pub name: Entity<InputState>,
    pub url: Entity<InputState>,
    pub host: Entity<InputState>,
    pub port: Entity<InputState>,
    pub user: Entity<InputState>,
    pub password: Entity<InputState>,
    pub database: Entity<InputState>,
    pub custom_label: Entity<InputState>,
    pub key_password: Entity<InputState>,
    pub pattern: Entity<InputState>,
    pub comment: Entity<TextareaState>,
    pub sensitive: Entity<TextareaState>,
    pub env: Entity<Choices>,
    pub ssl: Entity<Choices>,
    pub ssh: Entity<Choices>,
    /// The rows the SSH drop-down was last given.
    pub ssh_rows: Vec<Choice>,
    pub ca: Entity<PathField>,
    pub cert: Entity<PathField>,
    pub key: Entity<PathField>,
    /// The errors, the marks and the disabled state the path fields were last given.
    pub paths_told: Option<PathsTold>,
}

/// The text fields whose value is a setting, with the setting each is.
const TEXTS: [Field; 6] = [Field::Name, Field::Host, Field::Port, Field::User, Field::Database, Field::EnvLabel];

fn choices(rows: Vec<Choice>, window: &mut Window, cx: &mut Context<Form>) -> Entity<Choices> {
    cx.new(|cx| SelectState::new(rows, None, window, cx))
}

fn row(value: impl Into<String>, label: impl Into<SharedString>) -> Choice {
    Choice { value: value.into(), label: label.into() }
}

/// A secret's text, read from the input's own buffer into a `SecretText`: one copy, and no `String` of it.
pub(crate) fn secret_of(input: &Entity<InputState>, cx: &App) -> SecretText {
    let rope = input.read(cx).text();
    SecretText::from_chunks(rope.len(), rope.chunks())
}

pub(super) fn is_blank(input: &Entity<InputState>, cx: &App) -> bool {
    input.read(cx).text().len() == 0
}

pub(super) fn set_text(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Form>) {
    let text = text.to_owned();
    input.update(cx, |input, cx| input.set_value(text, window, cx));
}

impl Inputs {
    pub fn new(window: &mut Window, cx: &mut Context<Form>) -> Self {
        let mut line =
            |placeholder: &'static str, masked: bool| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder));
        // A placeholder shows a format; an example of a name would read as one that is filled in.
        let (name, url) = (line("", false), line("postgres://user:password@host:5432/database", true));
        let (host, port, user) = (line("db.example.internal", false), line("5432", false), line("", false));
        let (password, key_password) = (line("", true), line("", true));
        let (database, custom_label) = (line("", false), line("e.g. perf-lab", false));
        let pattern = line("schema, database.schema or tmp_*", false);
        let mut area = |placeholder: &'static str, rows: usize| {
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(rows, rows + 4).placeholder(placeholder))
        };
        let (comment, sensitive) = (area("What this database is for", 2), area("public.users.email\npublic.cards.*", 4));
        let mut env_rows: Vec<Choice> = ENV_PRESETS.iter().map(|label| row(*label, *label)).collect();
        env_rows.push(row(CUSTOM, "Custom\u{2026}"));
        let env = choices(env_rows, window, cx);
        let ssl = choices(SSL_MODES.iter().map(|(mode, label)| row(format!("{mode:?}"), *label)).collect(), window, cx);
        let ssh = choices(Vec::new(), window, cx);
        let mut path = |label: &'static str| cx.new(|cx| PathField::new(PickKind::File, label, window, cx));
        let (ca, cert, key) = (path("CA Certificate"), path("Client Certificate"), path("Client Key"));
        Self {
            name,
            url,
            host,
            port,
            user,
            password,
            database,
            custom_label,
            key_password,
            pattern,
            comment,
            sensitive,
            env,
            ssl,
            ssh,
            ssh_rows: Vec::new(),
            ca,
            cert,
            key,
            paths_told: None,
        }
    }

    fn text(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::Host => &self.host,
            Field::Port => &self.port,
            Field::User => &self.user,
            Field::Database => &self.database,
            Field::EnvLabel => &self.custom_label,
            _ => &self.name,
        }
    }

    pub fn is_composing(&self, cx: &App) -> bool {
        let lines = [&self.name, &self.url, &self.host, &self.port, &self.user, &self.password, &self.database];
        let more = [&self.custom_label, &self.key_password, &self.pattern];
        lines.iter().chain(&more).any(|input| input.read(cx).is_composing())
            || [&self.comment, &self.sensitive].iter().any(|area| area.read(cx).is_composing())
            || [&self.ca, &self.cert, &self.key].iter().any(|path| path.read(cx).is_composing(cx))
    }

    /// What typing and choosing in each field does.
    pub fn listen(&self, window: &mut Window, cx: &mut Context<Form>) -> Vec<Subscription> {
        let mut out = Vec::new();
        for field in TEXTS {
            out.push(cx.subscribe_in(self.text(field), window, move |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    let edit = match field {
                        Field::Host => Edit::Host(text),
                        Field::Port => Edit::Port(text),
                        Field::User => Edit::User(text),
                        Field::Database => Edit::Database(text),
                        Field::EnvLabel => Edit::EnvLabel(text),
                        _ => Edit::Name(text),
                    };
                    this.edit(edit, window, cx);
                }
                InputEvent::Blur => this.left(field, cx),
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Focus => {}
            }));
        }
        for (input, field) in [(&self.password, Field::Password), (&self.key_password, Field::KeyPassword)] {
            out.push(cx.subscribe_in(input, window, move |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let typed = !is_blank(input, cx);
                    this.edit(if field == Field::Password { Edit::Password(typed) } else { Edit::KeyPassword(typed) }, window, cx);
                }
                InputEvent::PressEnter { .. } => this.save(window, cx),
                _ => {}
            }));
        }
        for (area, field) in [(&self.comment, Field::Comment), (&self.sensitive, Field::Sensitive)] {
            out.push(cx.subscribe_in(area, window, move |this, area, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = area.read(cx).value().to_string();
                    this.edit(if field == Field::Comment { Edit::Comment(text) } else { Edit::Sensitive(text) }, window, cx);
                }
                InputEvent::Blur => this.left(field, cx),
                _ => {}
            }));
        }
        out.push(cx.subscribe_in(&self.url, window, |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                // New text may hold a password: hidden again before it is drawn.
                input.update(cx, |input, cx| input.set_masked(true, window, cx));
                this.url_error = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.read_url(window, cx),
            _ => {}
        }));
        out.push(cx.subscribe_in(&self.pattern, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add_entry(window, cx),
            InputEvent::Change => {
                this.refused = None;
                cx.notify();
            }
            _ => {}
        }));
        for (path, field) in [(&self.ca, Field::CaPath), (&self.cert, Field::CertPath), (&self.key, Field::KeyPath)] {
            out.push(cx.subscribe_in(path, window, move |this, path, event: &PathFieldEvent, window, cx| match event {
                PathFieldEvent::Changed => {
                    let text = path.read(cx).value(cx);
                    let edit = match field {
                        Field::CaPath => Edit::CaPath(text),
                        Field::CertPath => Edit::CertPath(text),
                        _ => Edit::KeyPath(text),
                    };
                    this.touched.insert(field);
                    this.edit(edit, window, cx);
                }
                PathFieldEvent::Submitted => this.save(window, cx),
            }));
        }
        out.push(cx.subscribe_in(&self.env, window, |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
            let SelectEvent::Confirm(Some(value)) = event else { return };
            this.choose_label(value, window, cx);
        }));
        out.push(cx.subscribe_in(&self.ssl, window, |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
            let SelectEvent::Confirm(Some(value)) = event else { return };
            if let Some((mode, _)) = SSL_MODES.iter().find(|(mode, _)| format!("{mode:?}") == *value) {
                this.edit(Edit::SslMode(*mode), window, cx);
            }
        }));
        out.push(cx.subscribe_in(&self.ssh, window, |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
            let SelectEvent::Confirm(Some(value)) = event else { return };
            this.touched.insert(Field::SshConfig);
            this.edit(Edit::SshConfig(value.clone()), window, cx);
        }));
        out
    }
}

impl Form {
    pub(super) fn left(&mut self, field: Field, cx: &mut Context<Self>) {
        self.touched.insert(field);
        cx.notify();
    }

    fn choose_label(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let custom = value == CUSTOM;
        self.custom_label = custom;
        let label = if custom { String::new() } else { value.to_owned() };
        self.touched.insert(Field::EnvLabel);
        self.edit(Edit::EnvLabel(label), window, cx);
        if custom {
            self.inputs.custom_label.update(cx, |input, cx| input.focus(window, cx));
        }
    }
}
