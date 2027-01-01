//! The form of one connection, new or saved: what it holds and how it follows the store. Its fields are in
//! `form/inputs.rs`, what its buttons do in `form/actions.rs`, and it is drawn by the other files of `form/`.
//!
//! What to keep:
//! - Every change of a setting goes through `edit`, which applies the draft's rules and drops a test result.
//! - Nothing is saved or tested by itself. Reading the SSH list and, on its tab, the server's schemas is all the
//!   form asks for on its own.
//! - A secret stays in its input until it is sent to be saved, the form closes or the vault locks.

mod actions;
mod advanced;
mod general;
mod header;
mod inputs;
mod render;
mod schemas;
mod security;
mod sign_in;
mod test_panel;

use std::collections::HashSet;

use fugue_store::{DatabaseEvent, DatabaseStore, DbConnection, DbStatus, DbStep};
use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, FocusHandle, Pixels, Point, ScrollHandle, SharedString, Subscription, Window};
use ui_kit::{BannerTone, ContextMenu};

use crate::draft::Draft;
use crate::engines::engine;
use crate::fields::{Edit, Field, Tab};
use crate::validate::{error_of, errors, stops_test};
use inputs::Inputs;

pub enum FormEvent {
    /// The form is done with: show the list.
    Back,
    /// Show this connection instead, as after a copy.
    Open(String),
}

/// A save that is on its way.
struct Saving {
    ticket: u64,
    /// It carried a typed password or that of a URL, which the form no longer holds.
    sent_secret: bool,
}

/// What was asked of the whole form, which decides the errors that show before their field was left.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Nothing,
    Test,
    Save,
}

struct Test {
    ticket: u64,
    /// The steps the tested settings run.
    steps: Vec<DbStep>,
    /// Its end was scrolled to.
    shown: bool,
}

pub struct Form {
    store: Entity<DatabaseStore>,
    /// The workspace the form was opened in: its id and name, both empty with none.
    workspace: (String, SharedString),
    draft: Draft,
    /// The saved record, or the new form as it opened, to tell what has changed.
    base: Draft,
    seen: Option<DbConnection>,
    tab: Tab,
    inputs: Inputs,
    /// The settings that were left once: their errors show.
    touched: HashSet<Field>,
    asked: Asked,
    custom_label: bool,
    saving: Option<Saving>,
    copying: Option<u64>,
    deleting: Option<u64>,
    reading_url: Option<u64>,
    url_error: Option<&'static str>,
    test: Option<Test>,
    message: Option<(BannerTone, SharedString)>,
    /// The connection was deleted elsewhere: nothing can be saved over it.
    gone: bool,
    width: f32,
    scroll: ScrollHandle,
    /// The server's databases, offered next to the field.
    menu: Entity<ContextMenu>,
    /// Where the menu opens when the databases arrive.
    menu_wanted: Option<Point<Pixels>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for Form {}

impl Form {
    /// `record` is the saved connection to change, or nothing for a new one.
    pub fn new(
        store: Entity<DatabaseStore>,
        workspace: (String, SharedString),
        record: Option<DbConnection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = record.as_ref().map_or_else(|| Draft::new(&workspace.0), Draft::of);
        let inputs = Inputs::new(window, cx);
        let mut subscriptions = inputs.listen(window, cx);
        subscriptions.push(cx.observe_in(&store, window, |this, _, window, cx| this.store_changed(window, cx)));
        subscriptions.push(cx.subscribe_in(&store, window, |this, _, event: &DatabaseEvent, window, cx| this.told(event, window, cx)));
        let menu = cx.new(ContextMenu::new);
        let mut this = Self {
            store,
            workspace,
            base: draft.clone(),
            draft,
            seen: record,
            tab: Tab::General,
            inputs,
            touched: HashSet::new(),
            asked: Asked::Nothing,
            custom_label: false,
            saving: None,
            copying: None,
            deleting: None,
            reading_url: None,
            url_error: None,
            test: None,
            message: None,
            gone: false,
            width: 0.0,
            scroll: ScrollHandle::new(),
            menu,
            menu_wanted: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.fill(window, cx);
        this.ensure_reads(cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.saved() {
            window.focus(&self.focus, cx);
        } else {
            self.inputs.name.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub fn is_composing(&self, cx: &gpui::App) -> bool {
        self.inputs.is_composing(cx)
    }

    /// The one way a setting changes here.
    fn edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        self.draft.apply(edit);
        self.message = None;
        self.drop_test(cx);
        cx.notify();
    }

    /// Whether an error of this setting is said: after it was left, after a save, or after a test that it stops.
    fn says(&self, field: Field) -> bool {
        let asked = match self.asked {
            Asked::Nothing => false,
            Asked::Test => stops_test(field),
            Asked::Save => true,
        };
        asked || self.touched.contains(&field)
    }

    fn error(&self, field: Field, cx: &gpui::App) -> Option<&'static str> {
        if !self.says(field) {
            return None;
        }
        let state = self.store.read(cx).state();
        let choices = state.ssh_choices(&self.workspace.0).and_then(|read| read.value());
        error_of(&errors(&self.draft, choices.map_or(&[], Vec::as_slice)), field)
    }

    /// The database the schemas are read of: the typed one where schemas belong to a database.
    fn schema_database(&self) -> String {
        if engine(self.draft.engine).schemas_of_database {
            self.draft.database.trim().to_owned()
        } else {
            String::new()
        }
    }

    /// Asks for what the shown tab needs and was not asked for yet. A failed read waits for Retry.
    fn ensure_reads(&mut self, cx: &mut Context<Self>) {
        let (workspace, id) = (self.workspace.0.clone(), self.draft.id.clone());
        let database = self.schema_database();
        let state = self.store.read(cx).state();
        let unread = state.ssh_choices(&workspace).is_none_or(|read| *read.status() == DbStatus::NotRead);
        let schemas = self.tab == Tab::Schemas && !id.is_empty() && state.all_schemas(&workspace, &id, &database).is_none();
        self.store.update(cx, |store, cx| {
            if unread {
                store.read_ssh_choices(&workspace, cx);
            }
            if schemas {
                store.read_all_schemas(&workspace, &id, &database, cx);
            }
        });
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        // "Saved." belongs to where it was said; a warning or a failure stays.
        self.message = self.message.take().filter(|(tone, _)| *tone != BannerTone::Success);
        self.tab = tab;
        self.scroll.set_offset(gpui::Point::default());
        self.ensure_reads(cx);
        cx.notify();
    }

    fn store_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state();
        if state.is_withheld(&self.workspace.0) {
            self.forget_secrets(window, cx);
            return cx.notify();
        }
        if self.test.as_ref().is_some_and(|test| state.test_run().is_none_or(|run| run.ticket() != test.ticket)) {
            self.test = None;
        }
        // The result is drawn under the steps: it is brought into view once, when it comes.
        let done = state.test_run().is_some_and(|run| *run.status() != DbStatus::Loading);
        if let Some(test) = self.test.as_mut().filter(|test| done && !test.shown) {
            test.shown = true;
            self.scroll.scroll_to_bottom();
        }
        if self.draft.saved() {
            let read = state.connection(&self.workspace.0, &self.draft.id);
            let record = read.and_then(|read| read.value()).cloned();
            let gone = record.is_none() && read.is_some_and(|read| matches!(read.status(), DbStatus::Failed(_)));
            match record {
                Some(record) if self.seen.as_ref() != Some(&record) => self.record_changed(record, window, cx),
                _ if gone && !self.gone => self.record_gone(cx),
                _ => {}
            }
        }
        if let Some(at) = self.menu_wanted {
            let read = self.store.read(cx).state().databases_of(&self.workspace.0, &self.draft.id);
            match read.map(|read| read.status().clone()) {
                Some(DbStatus::Loading) => {}
                Some(DbStatus::Loaded) => {
                    self.menu_wanted = None;
                    self.open_databases(at, window, cx);
                }
                _ => self.menu_wanted = None,
            }
        }
        self.sync_ssh(window, cx);
        self.ensure_reads(cx);
        cx.notify();
    }

    /// The record was changed elsewhere. A form with no changes of its own takes it.
    fn record_changed(&mut self, record: DbConnection, window: &mut Window, cx: &mut Context<Self>) {
        // While its own save runs, the record is taken when the save is told.
        if self.saving.is_some() {
            return;
        }
        if self.draft.is_dirty(&self.base) {
            self.message = Some((BannerTone::Warning, "This connection was changed elsewhere. Saving replaces it.".into()));
            self.seen = Some(record);
        } else {
            self.load(record, window, cx);
        }
    }

    fn record_gone(&mut self, cx: &mut Context<Self>) {
        self.gone = true;
        self.drop_test(cx);
        if self.deleting.is_some() || !self.draft.is_dirty(&self.base) {
            cx.emit(FormEvent::Back);
        } else {
            self.message = Some((BannerTone::Danger, "This connection was deleted. Your changes cannot be saved to it.".into()));
        }
    }

    /// Takes a saved record as both the form and what it is compared with.
    fn load(&mut self, record: DbConnection, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = Draft::of(&record);
        self.base = self.draft.clone();
        self.seen = Some(record);
        self.drop_test(cx);
        self.fill(window, cx);
    }
}
