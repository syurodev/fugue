//! `DatabaseSlot`: which page the slot shows, the start page or one connection's form, and the change from one to
//! the other. The connections themselves are in the sidebar (`tree`), which asks this slot to open forms. The list
//! is read when the slot is open and the app is not locked.

mod agent;
mod asks;

use std::time::Instant;

use fugue_store::{DatabaseStore, DbConnection, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Render, SharedString, Subscription, Window};
use ui_kit::{screen_px, Leaves, Swap};

use crate::form::{Form, FormEvent};
use crate::table::{TableTabs, TableTabsEvent, TableTarget};

enum Page {
    Start,
    Form(Entity<Form>),
    Tables(Entity<TableTabs>),
}

impl Page {
    fn is(&self, other: &Page) -> bool {
        match (self, other) {
            (Self::Start, Self::Start) => true,
            (Self::Form(form), Self::Form(other)) => form == other,
            (Self::Tables(tables), Self::Tables(other)) => tables == other,
            _ => false,
        }
    }
}

/// What the sidebar asks the slot for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    New,
    Edit(String),
    Duplicate(String),
    OpenTable(TableTarget),
}

/// What the slot tells the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotEvent {
    /// The start page asks for the connections in the sidebar.
    ShowConnections,
    /// A save or a copy stands: this connection is the one to show in the tree.
    Saved { workspace: String, id: String },
}

pub struct DatabaseSlot {
    pub(crate) store: Entity<DatabaseStore>,
    /// The workspace the slot was opened from: its id and name, both empty with none.
    pub(crate) workspace: (String, SharedString),
    page: Page,
    tables: Option<Entity<TableTabs>>,
    _tables_sub: Option<Subscription>,
    /// The change of page that is still drawn, and the page that leaves, if one does.
    leaving: Option<(Swap, Option<Page>)>,
    /// The slot is in the grid.
    open: bool,
    locked: bool,
    /// The sidebar shows the connections.
    pub(crate) listed_beside: bool,
    copying: Option<asks::Copying>,
    /// What was asked from the sidebar and not done, and why.
    pub(crate) failure: Option<(&'static str, SharedString)>,
    /// When the slot was last opened, while it is.
    opened_at: Option<Instant>,
    focus: FocusHandle,
    form_events: Vec<Subscription>,
    /// A fill of an agent that has no form (`slot/agent.rs`).
    waiting: Option<agent::Waiting>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SlotEvent> for DatabaseSlot {}

impl DatabaseSlot {
    pub fn new(store: Entity<DatabaseStore>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            workspace: Default::default(),
            page: Page::Start,
            tables: None,
            _tables_sub: None,
            leaving: None,
            open: false,
            locked: false,
            listed_beside: false,
            copying: None,
            failure: None,
            opened_at: None,
            focus: cx.focus_handle(),
            form_events: Vec::new(),
            waiting: None,
            _subscriptions: vec![observe],
        }
    }

    /// The workspace the slot was opened from; empty with none.
    pub fn workspace_id(&self) -> &str {
        &self.workspace.0
    }

    /// The workspace the slot is for, as `sync` was told it: its id and name.
    pub fn workspace(&self) -> Option<(String, String)> {
        (!self.workspace.0.is_empty()).then(|| (self.workspace.0.clone(), self.workspace.1.to_string()))
    }

    /// The saved connection whose form is on screen, with the workspace it was opened in.
    pub fn open_connection(&self, cx: &App) -> Option<(String, String)> {
        let Page::Form(form) = &self.page else { return None };
        let form = self.open.then(|| form.read(cx))?;
        let id = form.connection_id();
        (!id.is_empty()).then(|| (form.workspace().0, id.to_owned()))
    }

    /// Follows the app: whether the slot is on screen, whether the sidebar shows the connections, whether the app
    /// is locked and its workspace. A form that is open keeps the workspace it was opened in, and empties its
    /// secret fields itself when the vault locks.
    pub fn sync(&mut self, open: bool, listed_beside: bool, locked: bool, workspace: Option<(String, String)>, cx: &mut Context<Self>) {
        let workspace = workspace.map_or_else(Default::default, |(id, name)| (id, SharedString::from(name)));
        let changed = self.workspace != workspace;
        let moved = self.workspace.0 != workspace.0;
        self.workspace = workspace;
        self.locked = locked;
        if std::mem::replace(&mut self.listed_beside, listed_beside) != listed_beside {
            cx.notify();
        }
        if moved {
            // A fill that waits is of the workspace that was left.
            (self.failure, self.waiting) = (None, None);
            self.drop_untouched_form(cx);
            if let Some(tables) = &self.tables {
                let ws = self.workspace.0.clone();
                tables.update(cx, |tables, cx| tables.set_workspace(ws, cx));
            }
            if matches!(self.page, Page::Tables(_)) {
                (self.page, self.leaving) = (Page::Start, None);
            }
        }
        // Closed, or given to another module: the form waits as it was, without its secrets.
        if std::mem::replace(&mut self.open, open) != open {
            cx.notify();
            self.opened_at = open.then(|| cx.background_executor().now());
            if !open {
                self.leaving = None;
                if let Page::Form(form) = &self.page {
                    form.update(cx, |form, cx| form.hidden(cx));
                }
            }
        }
        let unread = *self.store.read(cx).state().list_status(&self.workspace.0) == DbStatus::NotRead;
        if open && (changed || unread) {
            self.read_list(cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// A form of another workspace with nothing to lose does not stay over this one.
    fn drop_untouched_form(&mut self, cx: &mut Context<Self>) {
        let Page::Form(form) = &self.page else { return };
        if form.read(cx).workspace().0 != self.workspace.0 && form.clone().update(cx, |form, cx| form.discard_if_untouched(cx)) {
            (self.page, self.leaving) = (Page::Start, None);
            self.form_events.clear();
        }
    }

    /// The slot was opened: the list is read again.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.read_list(cx);
    }

    pub(crate) fn read_list(&mut self, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let workspace = self.workspace.0.clone();
        self.store.update(cx, |store, cx| store.read_list(&workspace, cx));
    }

    /// True while the slot shows the table workbench tabs.
    pub fn shows_tables(&self) -> bool {
        matches!(self.page, Page::Tables(_))
    }

    /// True while the slot shows a connection form.
    pub fn shows_form(&self) -> bool {
        matches!(self.page, Page::Form(_))
    }

    /// True while an input method holds uncommitted text in the form.
    pub fn is_composing(&self, cx: &App) -> bool {
        match &self.page {
            Page::Form(form) => form.read(cx).is_composing(cx),
            Page::Tables(tables) => tables.read(cx).is_composing(cx),
            Page::Start => false,
        }
    }

    /// Opens or focuses a table, view, or materialized view data tab.
    pub fn open_table(&mut self, target: TableTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::OpenTable(target), window, cx);
    }

    pub(crate) fn show_table(&mut self, target: TableTarget, window: &mut Window, cx: &mut Context<Self>) {
        let tables = match &self.tables {
            Some(existing) => existing.clone(),
            None => {
                let (store, ws) = (self.store.clone(), self.workspace.0.clone());
                let entity = cx.new(|cx| TableTabs::new(store, ws, cx));
                let sub = cx.subscribe_in(&entity, window, |this, _, event: &TableTabsEvent, window, cx| {
                    if matches!(event, TableTabsEvent::Empty) && matches!(this.page, Page::Tables(_)) {
                        this.back_to_start(true, window, cx);
                    }
                });
                self.tables = Some(entity.clone());
                self._tables_sub = Some(sub);
                entity
            }
        };
        tables.update(cx, |tables, cx| tables.open(target, None, window, cx));
        self.show(Page::Tables(tables), true, window, cx);
    }

    /// Opens the form of a new connection.
    pub fn new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::New, window, cx);
    }

    /// Opens the form of a saved connection.
    pub fn edit_connection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::Edit(id), window, cx);
    }

    /// Copies a saved connection and opens the form of the copy.
    pub fn duplicate_connection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::Duplicate(id), window, cx);
    }

    /// False for a connection whose details are not known: a form of it would save an empty one.
    fn open_form_in(
        &mut self,
        workspace: (String, SharedString),
        id: Option<String>,
        take_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = self.store.read(cx).state();
        let record = match id {
            Some(id) => match state.detailed(&workspace.0, &id) {
                Some(record) => Some(record.clone()),
                None => return false,
            },
            None => None,
        };
        let form = self.mount(workspace, record, window, cx);
        if take_focus {
            form.update(cx, |form, cx| form.focus(window, cx));
        }
        true
    }

    /// A new form over `record`, or an empty one, in place of the page.
    fn mount(
        &mut self,
        workspace: (String, SharedString),
        record: Option<DbConnection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Form> {
        let store = self.store.clone();
        let form = cx.new(|cx| Form::new(store, workspace, record, window, cx));
        let told = cx.subscribe_in(&form, window, Self::form_told);
        // The window asks the slot what an agent's form holds, so it hears of every change of that form.
        let changed = cx.observe(&form, |_, form, cx| {
            if form.read(cx).held_a_fill() {
                cx.notify();
            }
        });
        self.form_events = vec![told, changed];
        self.show(Page::Form(form.clone()), true, window, cx);
        form
    }

    fn form_told(&mut self, form: &Entity<Form>, event: &FormEvent, window: &mut Window, cx: &mut Context<Self>) {
        // What ends by itself, once a delete or a copy answers, moves the keyboard only if it was in the form
        // of a slot that is on screen.
        let had = self.open && form.read(cx).holds_focus(window, cx);
        match event {
            FormEvent::Back => self.back_to_start(true, window, cx),
            FormEvent::Removed => self.back_to_start(had, window, cx),
            // The copy opens where its original is, whatever the slot is for by now.
            FormEvent::Open(id) => {
                let workspace = form.read(cx).workspace();
                cx.emit(SlotEvent::Saved { workspace: workspace.0.clone(), id: id.clone() });
                if !self.open_form_in(workspace, Some(id.clone()), had, window, cx) {
                    self.back_to_start(had, window, cx);
                }
            }
            FormEvent::Then(ask) => self.answer(ask.clone(), window, cx),
            FormEvent::Saved(id) => {
                cx.emit(SlotEvent::Saved { workspace: form.read(cx).workspace().0, id: id.clone() });
                cx.notify();
            }
        }
    }

    fn back_to_start(&mut self, take_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Page::Start, false, window, cx);
        if take_focus {
            window.focus(&self.focus, cx);
        }
        self.read_list(cx);
    }

    fn show(&mut self, page: Page, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // What the page shows next is not the fill that waits.
        self.waiting = None;
        if matches!(page, Page::Start) {
            self.form_events.clear();
        }
        // The start page over itself is not a change.
        if self.page.is(&page) {
            return;
        }
        let was = std::mem::replace(&mut self.page, page);
        // A slot that is only just opening moves in as a module does (FUG-638): a change of page in that time has
        // no movement of its own, which would run over the first on the same surface.
        let (now, reduced) = (cx.background_executor().now(), cx.reduce_motion());
        let opening = self.opened_at.is_some_and(|at| now.saturating_duration_since(at) < Swap::new(at, forward).length(reduced));
        // The keyboard stays instant.
        if window.last_input_was_keyboard() || opening {
            self.leaving = None;
        } else {
            self.leaving = Some(match self.leaving.take() {
                None => (Swap::new(now, forward), Some(was)),
                // A change during a change goes on from what is on screen.
                Some((swap, earlier)) => {
                    let back = earlier.as_ref().is_some_and(|earlier| earlier.is(&self.page));
                    let (swap, leaves) = swap.onto(now, back, forward, reduced);
                    let leaving = match leaves {
                        Leaves::Earlier => earlier,
                        Leaves::Newer => Some(was),
                        Leaves::Nothing => None,
                    };
                    (swap, leaving)
                }
            });
        }
        cx.notify();
    }

    fn draw(&mut self, page_is_leaving: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = if page_is_leaving { self.leaving.as_ref()?.1.as_ref()? } else { &self.page };
        Some(match page {
            Page::Start => self.start(cx),
            Page::Form(form) => form.clone().into_any_element(),
            Page::Tables(tables) => tables.clone().into_any_element(),
        })
    }
}

impl Render for DatabaseSlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.leaving.as_ref().and_then(|(swap, _)| swap.at(window, cx));
        if at.is_none() {
            self.leaving = None;
        }
        let Some(arriving) = self.draw(false, cx) else { return div().into_any_element() };
        let room = div().relative().flex().flex_col().size_full().min_h_0().overflow_hidden().track_focus(&self.focus);
        let Some(at) = at else { return room.child(arriving).into_any_element() };
        let leaving = self.draw(true, cx).filter(|_| at.leaving > 0.0);
        let under = leaving.map(|page| {
            let held = div().absolute().inset_0().flex().flex_col().opacity(at.leaving).child(page);
            // Over the page that leaves and under the new one: nothing falls through to what is going.
            [held.into_any_element(), div().absolute().inset_0().occlude().into_any_element()]
        });
        let shift = f32::from(at.shift);
        let over = div().absolute().left_0().right_0().top(screen_px(shift)).bottom(screen_px(-shift));
        let over = over.flex().flex_col().opacity(at.arriving).child(arriving);
        room.children(under.into_iter().flatten()).child(over).into_any_element()
    }
}
