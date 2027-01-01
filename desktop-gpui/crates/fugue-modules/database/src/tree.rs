//! `DatabaseTree`: the connections of the workspace and what is under them, in the sidebar (FUG-529). The store
//! holds what is read and which nodes are open; this keeps only what is the window's own: the filter, the
//! selection, and a place that was asked to be shown and has not arrived yet.
//!
//! What to keep:
//! - The rows are made by `build` when the store or the filter changes, and while the tree is on screen.
//! - Nothing under a node is read until it is open. Showing the tree opens nothing.

mod actions;
mod build;
mod catalog;
mod draw;
mod menu;
mod neighbour;
mod password;
mod row;
mod target;
mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use fugue_store::{DatabaseEvent, DatabaseStore, DbStatus};
use gpui::prelude::*;
use gpui::{App, Context, Entity, EventEmitter, FocusHandle, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use ui_kit::{ContextMenu, ListEvent, ListRow, VirtualList};

use build::{build, Blank};
use row::{Kind, Row};
pub use target::TreeTarget;

use crate::engines::engine;

/// What the tree asks the window to do in the Database slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeEvent {
    New,
    Edit(String),
    Duplicate(String),
}

/// What the rows are drawn from.
#[derive(Default)]
pub(crate) struct Drawn {
    pub rows: Vec<Row>,
    index: HashMap<SharedString, usize>,
    /// The connection whose form is open.
    pub marked: Option<String>,
}

impl Drawn {
    pub fn row(&self, key: &str) -> Option<&Row> {
        self.index.get(key).and_then(|&at| self.rows.get(at))
    }

    fn take(&mut self, rows: Vec<Row>) {
        self.index = rows.iter().enumerate().map(|(at, row)| (row.key.clone(), at)).collect();
        self.rows = rows;
    }

    /// The connections in the order of their rows, each with the key of its row.
    fn connections(&self) -> impl Iterator<Item = (&str, &SharedString)> {
        self.rows.iter().filter_map(|row| match &row.kind {
            Kind::Connection(c) => Some((c.id.as_str(), &row.key)),
            _ => None,
        })
    }
}

/// The selected row and, where it names something, the connection it is of.
struct Selected {
    key: SharedString,
    connection: Option<String>,
}

pub struct DatabaseTree {
    store: Entity<DatabaseStore>,
    /// The workspace the Database slot is for: its id and name, both empty with none.
    workspace: (String, SharedString),
    /// The sidebar shows the tree.
    shown: bool,
    locked: bool,
    filter: Entity<InputState>,
    list: Entity<VirtualList>,
    drawn: Rc<RefCell<Drawn>>,
    blank: Option<Blank>,
    selected: Option<Selected>,
    /// A place asked for whose row is not there yet.
    pending: Option<TreeTarget>,
    marked: Option<(String, String)>,
    /// Why the last delete or password was not taken.
    notice: Option<SharedString>,
    /// The deletes and passwords sent from here.
    writes: HashSet<u64>,
    menu: Entity<ContextMenu>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TreeEvent> for DatabaseTree {}

impl DatabaseTree {
    pub fn new(store: Entity<DatabaseStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let drawn: Rc<RefCell<Drawn>> = Rc::default();
        let (rows, tree) = (drawn.clone(), cx.weak_entity());
        let list = cx.new(|cx| {
            let draw = move |state: &ui_kit::RowState, _: &mut Window, cx: &mut App| draw::row(&rows.borrow(), &tree, state, cx);
            VirtualList::new(draw, window, cx)
        });
        let subscriptions = vec![
            cx.observe(&store, |this: &mut Self, _, cx| this.rebuild(cx)),
            cx.subscribe(&store, Self::told),
            cx.subscribe_in(&list, window, Self::listed),
            cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.pending = None;
                    this.rebuild(cx);
                }
            }),
        ];
        let menu = cx.new(ContextMenu::new);
        Self {
            store,
            workspace: Default::default(),
            shown: false,
            locked: false,
            filter,
            list,
            drawn,
            blank: None,
            selected: None,
            pending: None,
            marked: None,
            notice: None,
            writes: HashSet::new(),
            menu,
            _subscriptions: subscriptions,
        }
    }

    /// The field the sidebar shows over the tree.
    pub fn filter(&self) -> &Entity<InputState> {
        &self.filter
    }

    pub fn is_composing(&self, cx: &App) -> bool {
        self.filter.read(cx).is_composing()
    }

    /// The focus handle of the list: the keyboard cursor is drawn while it holds the focus.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        gpui::Focusable::focus_handle(self.list.read(cx), cx)
    }

    pub fn workspace_id(&self) -> &str {
        &self.workspace.0
    }

    /// The key of the selected row.
    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref().map(|selected| &selected.key)
    }

    /// The connection of the selected row.
    pub fn selected_connection(&self) -> Option<&str> {
        self.selected.as_ref()?.connection.as_deref()
    }

    /// Follows the app: whether the sidebar shows the tree, whether the app is locked and the workspace of the
    /// Database slot. The list of connections is read when the tree comes into view; no server is connected to.
    pub fn sync(&mut self, shown: bool, locked: bool, workspace: Option<(String, String)>, cx: &mut Context<Self>) {
        let workspace = workspace.map_or_else(Default::default, |(id, name)| (id, SharedString::from(name)));
        let changed = self.workspace != workspace;
        // No id is not another workspace: a lost host lists none for a while.
        let moved = !workspace.0.is_empty() && self.workspace.0 != workspace.0;
        self.workspace = workspace;
        self.locked = locked;
        if moved {
            (self.selected, self.pending, self.notice) = (None, None, None);
        }
        let came = shown && !self.shown;
        if self.shown && !shown {
            // A menu left open would come back with the tree.
            self.menu = cx.new(ContextMenu::new);
        }
        self.shown = shown;
        if !shown {
            return;
        }
        let unread = *self.store.read(cx).state().list_status(&self.workspace.0) == DbStatus::NotRead;
        if !locked && (came || moved || unread) {
            let id = self.workspace.0.clone();
            self.store.update(cx, |store, cx| store.read_list(&id, cx));
        }
        if came || changed {
            self.rebuild(cx);
        }
    }

    /// Marks the connection whose form is open, by its workspace and id.
    pub fn set_marked(&mut self, marked: Option<(String, String)>, cx: &mut Context<Self>) {
        if self.marked != marked {
            self.marked = marked;
            self.mark(cx);
        }
    }

    fn mark(&mut self, cx: &mut Context<Self>) {
        let here = self.marked.as_ref().filter(|(workspace, _)| *workspace == self.workspace.0);
        let id = here.map(|(_, id)| id.clone());
        if self.drawn.borrow().marked != id {
            self.drawn.borrow_mut().marked = id;
            self.list.update(cx, |_, cx| cx.notify());
        }
    }

    /// Unfolds the parents of a place, selects its row and scrolls to it, now or when it has arrived.
    pub fn reveal(&mut self, target: TreeTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.filter.read(cx).value().is_empty() {
            self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        }
        let (workspace, id) = (self.workspace.0.clone(), target.connection().to_owned());
        let record = self.store.read(cx).state().connection(&workspace, &id).and_then(|read| read.value());
        let database_level = record.is_none_or(|record| engine(record.engine).database_level);
        let parents = target.parents(database_level);
        self.store.update(cx, |store, cx| {
            for node in &parents {
                store.open(&workspace, node, cx);
            }
        });
        self.pending = Some(target);
        self.rebuild(cx);
    }

    fn settle_pending(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.pending.as_ref().map(TreeTarget::row_key) else { return };
        let Some(connection) = self.drawn.borrow().row(&key).map(|row| row.connection_id().map(str::to_owned)) else { return };
        self.pending = None;
        self.select(key.clone(), connection, cx);
        self.list.update(cx, |list, cx| list.reveal(&key, cx));
    }

    fn select(&mut self, key: SharedString, connection: Option<String>, cx: &mut Context<Self>) {
        self.selected = Some(Selected { key: key.clone(), connection });
        self.list.update(cx, |list, cx| list.set_selected(Some(key), cx));
    }

    /// Makes the rows again. Out of view nothing is made: they are when the tree comes back.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let (workspace, name) = (self.workspace.0.clone(), self.workspace.1.clone());
        let filter = self.filter.read(cx).value();
        let built = build(self.store.read(cx).state(), &workspace, &name, &filter);
        self.mark(cx);
        if built.blank == self.blank && built.rows == self.drawn.borrow().rows {
            return self.settle_pending(cx);
        }
        let heir = self.heir(&built.rows, cx);
        let rows: Vec<ListRow> = built.rows.iter().map(list_row).collect();
        self.blank = built.blank;
        self.drawn.borrow_mut().take(built.rows);
        self.list.update(cx, |list, cx| list.set_rows(rows, cx));
        if let Some((key, connection)) = heir {
            self.select(key, Some(connection), cx);
        }
        self.settle_pending(cx);
        cx.notify();
    }

    /// Where the selection goes when its connection is gone from the workspace: the neighbour's row.
    fn heir(&mut self, next: &[Row], cx: &App) -> Option<(SharedString, String)> {
        let gone = self.selected.as_ref()?.connection.clone()?;
        let listed = self.store.read(cx).state().connections(&self.workspace.0).any(|c| c.id == gone);
        if listed {
            return None;
        }
        self.selected = None;
        let drawn = self.drawn.borrow();
        let before: Vec<&str> = drawn.connections().map(|(id, _)| id).collect();
        let stays = |id: &str| next.iter().any(|row| row.connection_id() == Some(id));
        let found = neighbour::neighbour(&before, &gone, stays)?;
        let key = drawn.connections().find(|(id, _)| *id == found)?.1.clone();
        Some((key, found.to_owned()))
    }

    fn told(&mut self, _: Entity<DatabaseStore>, event: &DatabaseEvent, cx: &mut Context<Self>) {
        match event {
            // Of the tree's own writes, only a failure has something to say; the answer drops the ticket either way.
            DatabaseEvent::Settled { ticket, result: Err(failure), .. } if self.writes.remove(ticket) => {
                self.notice = Some(failure.message.into());
                cx.notify();
            }
            DatabaseEvent::Settled { ticket, .. } => {
                self.writes.remove(ticket);
            }
            // The host is back: what is open and was lost with it is asked for again.
            DatabaseEvent::Available => self.reopen_lost(cx),
            _ => {}
        }
    }

    fn reopen_lost(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let lost: Vec<_> = self
            .drawn
            .borrow()
            .rows
            .iter()
            .filter_map(|row| match &row.kind {
                Kind::Failed(failed) if failed.code == "unavailable" || failed.code.is_empty() => failed.node.clone(),
                _ => None,
            })
            .collect();
        let workspace = self.workspace.0.clone();
        self.store.update(cx, |store, cx| {
            for node in &lost {
                store.open(&workspace, node, cx);
            }
        });
    }

    fn listed(&mut self, _: &Entity<VirtualList>, event: &ListEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ListEvent::Select(key) => {
                let Some(connection) = self.drawn.borrow().row(key).map(|row| row.connection_id().map(str::to_owned)) else { return };
                (self.pending, self.notice) = (None, None);
                self.select(key.clone(), connection, cx);
                cx.notify();
            }
            ListEvent::Activate { key, .. } => self.activate(key, window, cx),
            ListEvent::Toggle { key, expanded } => self.fold(key, *expanded, cx),
            ListEvent::Menu { key, at } => self.open_menu(key, *at, window, cx),
        }
    }
}

fn list_row(row: &Row) -> ListRow {
    let listed = match row.kind {
        Kind::Group(_) => ListRow::group(row.key.clone(), None),
        _ => ListRow::item(row.key.clone()).depth(row.depth),
    };
    let listed = match row.open {
        Some(open) => listed.expandable(open),
        None => listed,
    };
    match row.selectable() {
        true => listed,
        false => listed.unselectable(),
    }
}
