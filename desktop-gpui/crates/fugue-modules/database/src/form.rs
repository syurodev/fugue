//! The form of one connection, new or saved: what it holds. Its fields are made in `form/inputs.rs` and follow
//! the draft through `form/sync.rs`; `form/follow.rs` takes what the store says, `form/actions.rs` is what the
//! buttons do, `form/secrets.rs` every way a secret leaves the fields, `form/errors.rs` what is wrong and where
//! the keyboard goes for it. The other files of `form/` draw it.
//!
//! What to keep:
//! - Every change of a setting goes through `Draft::apply`, by way of `edit` when it is the user's: the fields
//!   then show what the draft's rules made of it, and a test result is dropped.
//! - Nothing is saved or tested by itself. Reading the SSH list and, on its tab, the server's schemas is all the
//!   form asks for on its own.
//! - A secret stays in its input until it is sent to be saved or the form is left, hidden or locked.
//! - What describes a state (a secret that is gone, a record changed or deleted elsewhere, a locked vault) is
//!   drawn from that state and stays until the state ends. `failure` is only how the last action went.

mod actions;
mod advanced;
mod agent;
mod errors;
mod follow;
mod general;
mod header;
mod inputs;
mod render;
mod schema_list;
mod schemas;
mod secrets;
mod security;
mod sign_in;
mod sync;
mod test_panel;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use fugue_store::{DatabaseEvent, DatabaseStore, DbConnection, DbStatus, DbStep};
use gpui::prelude::*;
use gpui::{AnyWindowHandle, Context, Entity, EventEmitter, FocusHandle, Pixels, Point, ScrollHandle, SharedString, Subscription, Window};
use ui_kit::ContextMenu;

use crate::draft::Draft;
use crate::engines::engine;
use crate::fields::{Edit, Field, Tab};
use crate::schema_filter::Refused;
use crate::slot::Ask;
use crate::validate::Errors;
pub(crate) use inputs::secret_of;
use inputs::Inputs;
use schema_list::SchemaList;

#[derive(Clone)]
pub enum FormEvent {
    /// The user left the form: show the start page.
    Back,
    /// Its connection is deleted: show the start page.
    Removed,
    /// Show this connection instead, as after a copy.
    Open(String),
    /// The user left the form for what was asked of the slot.
    Then(Ask),
    /// A save stands, of the connection with this id. The form stays.
    Saved(String),
}

/// A save that is on its way.
struct Saving {
    ticket: u64,
    /// It carried a password, typed or held for a URL, which the form no longer has.
    password: bool,
    key_password: bool,
}

/// What was asked of the whole form, which decides the errors that show before their field was left.
#[derive(Clone, Copy, Default)]
struct Asked {
    test: bool,
    save: bool,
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
    /// What stops a save, and a test, as of the last change.
    found: Errors,
    stopping: Errors,
    /// The secrets that are too long for the host.
    long: Errors,
    custom_label: bool,
    schema_list: SchemaList,
    saving: Option<Saving>,
    copying: Option<u64>,
    deleting: Option<u64>,
    /// Alive while the question about deleting is open: its answer holds the other end.
    question: Weak<()>,
    url_error: Option<&'static str>,
    /// The change of the schema filter that was just refused.
    refused: Option<Refused>,
    test: Option<Test>,
    failure: Option<SharedString>,
    /// The save just made, confirmed beside the button until the next change.
    saved_note: bool,
    /// The record was changed elsewhere under changes made here.
    changed_elsewhere: bool,
    /// The connection was deleted: nothing can be saved over it.
    gone: bool,
    /// The fill an agent put here.
    agent: agent::Agent,
    /// It was deleted from this form, which is leaving: nothing is said of it.
    deleted_here: bool,
    window: AnyWindowHandle,
    width: f32,
    scroll: ScrollHandle,
    /// The field to bring into view, and whether that is still to be done.
    wanted: Option<Field>,
    reveal: Rc<Cell<bool>>,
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
        let (schema_list, ticked) = SchemaList::new(window, cx);
        subscriptions.push(ticked);
        let mut this = Self {
            store,
            workspace,
            base: draft.clone(),
            draft,
            seen: record,
            tab: Tab::General,
            inputs,
            touched: HashSet::new(),
            asked: Asked::default(),
            found: Errors::new(),
            stopping: Errors::new(),
            long: Errors::new(),
            custom_label: false,
            schema_list,
            saving: None,
            copying: None,
            deleting: None,
            question: Weak::new(),
            url_error: None,
            refused: None,
            test: None,
            failure: None,
            saved_note: false,
            changed_elsewhere: false,
            gone: false,
            agent: Default::default(),
            deleted_here: false,
            window: window.window_handle(),
            width: 0.0,
            scroll: ScrollHandle::new(),
            wanted: None,
            reveal: Rc::default(),
            menu,
            menu_wanted: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.sync_all(window, cx);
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

    /// Whether the keyboard is in the form.
    pub fn holds_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// The saved connection the form is of; empty for a new one.
    pub(crate) fn connection_id(&self) -> &str {
        &self.draft.id
    }

    /// A new connection's form with nothing in it yet: asked for again, it is the one.
    pub(crate) fn is_fresh(&self, cx: &gpui::App) -> bool {
        !self.draft.saved() && self.draft.is_untouched(&self.base, &self.inputs.url.read(cx).value())
    }

    /// A save or a copy is on its way: nothing leaves the form until it has answered.
    pub(crate) fn is_held(&self) -> bool {
        !self.draft.may_leave()
    }

    /// The workspace the form was opened in.
    pub fn workspace(&self) -> (String, SharedString) {
        self.workspace.clone()
    }

    pub fn is_composing(&self, cx: &gpui::App) -> bool {
        self.inputs.is_composing(cx)
    }

    /// The one way the user changes a setting. Nothing changes while a save is on its way.
    fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.saving {
            return;
        }
        let before = self.draft.clone();
        let named = edit.field();
        // Picked again, also the same one: the label is confirmed.
        self.agent.label_confirmed |= matches!(edit, Edit::EnvLabel(_));
        self.draft.apply(edit);
        self.user_changed(&before, named);
        (self.failure, self.saved_note, self.refused) = (None, false, None);
        self.drop_test(cx);
        self.sync_inputs(Some(&before), window, cx);
        self.refresh(cx);
        cx.notify();
    }

    /// Whether the form says that its connection was deleted by someone else.
    fn said_gone(&self) -> bool {
        self.gone && !self.deleted_here
    }

    /// The database the schemas are read of: the saved one, which is what the host opens for them.
    fn schema_database(&self) -> String {
        if engine(self.draft.engine).schemas_of_database {
            self.base.database.trim().to_owned()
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
        self.tab = tab;
        // A menu that is still being read for does not open over another tab.
        self.menu_wanted = None;
        self.refused = None;
        self.scroll.set_offset(gpui::Point::default());
        self.ensure_reads(cx);
        self.refresh(cx);
        cx.notify();
    }
}

#[cfg(test)]
#[path = "form/agent_tests.rs"]
mod agent_tests;
