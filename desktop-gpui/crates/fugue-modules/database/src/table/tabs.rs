//! Closable, deduplicated, non-persisted tabs of open tables in the Database slot (FUG-531).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

use fugue_store::{DatabaseEvent, DatabaseStore, DbFkJump, DbObjectKind, DbTableKey};
use gpui::prelude::*;
use gpui::{div, Context, Entity, EventEmitter, Render, SharedString, Subscription, Window};
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{closable_tabs, ClosableTab, TabEvent, TabHistory, Tokens};

use crate::table::view::{TableWorkbench, WorkbenchEvent};
use crate::table::TableTarget;
use crate::tree::password;

pub enum TableTabsEvent {
    /// All table tabs were closed: the slot may return to the start page.
    Empty,
}

struct OpenTab {
    view: Entity<TableWorkbench>,
    _events: Subscription,
}

pub struct TableTabs {
    owner: u64,
    store: Entity<DatabaseStore>,
    workspace_id: String,
    order: Vec<SharedString>,
    tabs: HashMap<SharedString, OpenTab>,
    active: Option<SharedString>,
    history: TabHistory,
    /// Password ticket -> table keys waiting to retry opening once `ProvidePassword` succeeds.
    pending_passwords: HashMap<u64, DbTableKey>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TableTabsEvent> for TableTabs {}

impl TableTabs {
    pub fn new(store: Entity<DatabaseStore>, workspace_id: String, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&store, Self::store_event);
        let obs = cx.observe(&store, Self::reconcile_store);
        let release_store = store.clone();
        let release = cx.on_release(move |tabs: &mut Self, cx| {
            let keys = std::mem::take(&mut tabs.order);
            for tab_key in keys {
                if let Some(removed) = tabs.tabs.remove(&tab_key) {
                    let db_key = removed.view.read(cx).key().clone();
                    release_store.update(cx, |store, cx| store.close_table(&db_key, cx));
                }
            }
        });
        Self {
            owner: NEXT_OWNER.fetch_add(1, Ordering::Relaxed),
            store,
            workspace_id,
            order: Vec::new(),
            tabs: HashMap::new(),
            active: None,
            history: TabHistory::default(),
            pending_passwords: HashMap::new(),
            _subscriptions: vec![sub, obs, release],
        }
    }

    /// Unique owner id scoping this strip's sessions inside the shared `DatabaseStore`.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    /// Drops any tab whose session was removed from the store (e.g. on vault lock), clearing all view data.
    fn reconcile_store(&mut self, store: Entity<DatabaseStore>, cx: &mut Context<Self>) {
        let gone: Vec<SharedString> = self
            .order
            .iter()
            .filter(|tab_key| {
                let Some(tab) = self.tabs.get(*tab_key) else { return true };
                let db_key = tab.view.read(cx).key();
                store.read(cx).state().table_session(db_key).is_none()
            })
            .cloned()
            .collect();
        if gone.is_empty() {
            return;
        }
        for tab_key in &gone {
            if let Some(removed) = self.tabs.remove(tab_key) {
                let db_key = removed.view.read(cx).key().clone();
                self.pending_passwords.retain(|_, k| k != &db_key);
                removed.view.update(cx, |view, cx| view.clear_local(cx));
            }
            self.active = self.history.close(&self.order, self.active.as_ref(), tab_key);
            self.order.retain(|k| k != tab_key);
        }
        if self.order.is_empty() {
            self.active = None;
            cx.emit(TableTabsEvent::Empty);
        }
        cx.notify();
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn active_row_count(&self, cx: &gpui::App) -> usize {
        self.active.as_ref().and_then(|k| self.tabs.get(k)).map_or(0, |t| t.view.read(cx).row_count(cx))
    }

    pub fn active_filter_text(&self, cx: &gpui::App) -> String {
        self.active.as_ref().and_then(|k| self.tabs.get(k)).map_or_else(String::new, |t| t.view.read(cx).filter_text(cx))
    }

    pub fn is_composing(&self, cx: &gpui::App) -> bool {
        self.active.as_ref().and_then(|k| self.tabs.get(k)).is_some_and(|t| t.view.read(cx).is_composing(cx))
    }

    pub fn set_workspace(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        if self.workspace_id != workspace_id {
            self.close_all(cx);
            self.workspace_id = workspace_id;
        }
    }

    /// Opens or focuses a table tab. Deduplicates by `(connection, database, schema, object)`.
    pub fn open(&mut self, target: TableTarget, fk_jump: Option<DbFkJump>, window: &mut Window, cx: &mut Context<Self>) {
        let tab_key = target.tab_key();
        let db_key = target.key(self.owner, &self.workspace_id);
        let already = self.tabs.contains_key(&tab_key);
        if !already {
            let (owner, store, ws) = (self.owner, self.store.clone(), self.workspace_id.clone());
            let view = cx.new(|cx| TableWorkbench::new(owner, store, ws, target.clone(), window, cx));
            let sub = cx.subscribe_in(&view, window, Self::workbench_event);
            self.tabs.insert(tab_key.clone(), OpenTab { view, _events: sub });
            self.order.push(tab_key.clone());
        }
        self.active = Some(tab_key.clone());
        self.history.used(&tab_key);
        if !already || fk_jump.is_some() {
            self.store.update(cx, |store, cx| store.open_table(db_key, fk_jump, cx));
        }
        cx.notify();
    }

    pub fn close(&mut self, tab_key: &SharedString, cx: &mut Context<Self>) {
        let Some(removed) = self.tabs.remove(tab_key) else { return };
        let db_key = removed.view.read(cx).key().clone();
        removed.view.update(cx, |view, cx| view.clear_local(cx));
        let next = self.history.close(&self.order, self.active.as_ref(), tab_key);
        self.order.retain(|k| k != tab_key);
        self.pending_passwords.retain(|_, k| k != &db_key);
        self.store.update(cx, |store, cx| store.close_table(&db_key, cx));
        self.active = next;
        if self.order.is_empty() {
            cx.emit(TableTabsEvent::Empty);
        }
        cx.notify();
    }

    pub fn close_all(&mut self, cx: &mut Context<Self>) {
        let keys = std::mem::take(&mut self.order);
        let had_tabs = !keys.is_empty();
        self.active = None;
        self.pending_passwords.clear();
        for tab_key in keys {
            if let Some(removed) = self.tabs.remove(&tab_key) {
                let db_key = removed.view.read(cx).key().clone();
                removed.view.update(cx, |view, cx| view.clear_local(cx));
                self.store.update(cx, |store, cx| store.close_table(&db_key, cx));
            }
        }
        if had_tabs {
            cx.emit(TableTabsEvent::Empty);
        }
        cx.notify();
    }

    fn workbench_event(&mut self, view: &Entity<TableWorkbench>, event: &WorkbenchEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            WorkbenchEvent::FkJump { target, fk_jump } => {
                self.open(*target.clone(), Some(fk_jump.clone()), window, cx);
            }
            WorkbenchEvent::AskPassword { connection_id } => {
                let ws = self.workspace_id.clone();
                let Some(record) = self.store.read(cx).state().detailed(&ws, connection_id).cloned() else { return };
                let db_key = view.read(cx).key().clone();
                let weak = cx.weak_entity();
                password::ask_with(
                    self.store.clone(),
                    ws,
                    record,
                    move |ticket, _, cx| {
                        weak.update(cx, |tabs, _| {
                            tabs.pending_passwords.insert(ticket, db_key.clone());
                        })
                        .ok();
                    },
                    window,
                    cx,
                );
            }
        }
    }

    fn store_event(&mut self, _: Entity<DatabaseStore>, event: &DatabaseEvent, cx: &mut Context<Self>) {
        let DatabaseEvent::Settled { ticket, result, .. } = event else { return };
        let Some(db_key) = self.pending_passwords.remove(ticket) else { return };
        if result.is_ok() {
            self.store.update(cx, |store, cx| store.reload_table(&db_key, cx));
        }
    }

    fn tab_items(&self, cx: &gpui::App) -> Vec<ClosableTab> {
        self.order
            .iter()
            .filter_map(|key| {
                let tab = self.tabs.get(key)?;
                let target = tab.view.read(cx).target();
                let icon = match target.kind {
                    DbObjectKind::View => Lucide::Eye,
                    DbObjectKind::MaterializedView => Lucide::Layers,
                    _ => Lucide::Table,
                };
                Some(ClosableTab::new(key.clone(), target.display_name()).icon(icon).detail(target.qualified_display()))
            })
            .collect()
    }
}

impl Render for TableTabs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let items = self.tab_items(cx);
        let weak = cx.weak_entity();
        let strip = closable_tabs(("db-table-tabs", self.owner), items, self.active.clone(), move |event, _, cx| {
            weak.update(cx, |this, cx| match event {
                TabEvent::Select(key) => {
                    this.active = Some(key.clone());
                    this.history.used(key);
                    cx.notify();
                }
                TabEvent::Close(key) => this.close(key, cx),
                TabEvent::Move { key, to } => {
                    if let Some(from) = this.order.iter().position(|k| k == key) {
                        let moved = this.order.remove(from);
                        let at = (*to).min(this.order.len());
                        this.order.insert(at, moved);
                        cx.notify();
                    }
                }
                TabEvent::Keep(_) | TabEvent::Menu { .. } => {}
            })
            .ok();
        });
        let bar = div().w_full().px_2().pt_2().pb_1().border_b_1().border_color(t.border_subtle).bg(t.surface_base).child(strip);
        let body = self.active.as_ref().and_then(|k| self.tabs.get(k)).map(|tab| tab.view.clone());
        v_flex().size_full().min_h_0().bg(t.canvas_bg).child(bar).children(body.map(|view| div().flex_1().min_h_0().w_full().child(view)))
    }
}
