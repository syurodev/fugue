//! What a gesture on a row does: fold and unfold, put right a read that failed, the row's menu and what it picks.

use fugue_store::{DbIdent, DbNodeKey, DbObjectKind};
use gpui::{Context, Pixels, Point, SharedString, Window};
use ui_kit::copy_text;

use super::row::{Fix, Kind, Row};
use super::target::node_key;
use super::{menu, password, DatabaseTree, TreeEvent};
use crate::delete::ask_delete;
use crate::table::TableTarget;

impl DatabaseTree {
    fn row(&self, key: &str) -> Option<Row> {
        self.drawn.borrow().row(key).cloned()
    }

    pub(super) fn fold(&mut self, key: &str, open: bool, cx: &mut Context<Self>) {
        let Some(node) = self.row(key).and_then(|row| row.node()) else { return };
        let workspace = self.workspace.0.clone();
        self.store.update(cx, |store, cx| match open {
            true => store.open(&workspace, &node, cx),
            false => store.close(&workspace, &node, cx),
        });
    }

    /// Enter or a press: a row that unfolds does, one that failed is put right, and a table, view or materialized
    /// view opens its data tab.
    pub(super) fn activate(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(key) else { return };
        if let Some(open) = row.open {
            self.list.update(cx, |list, _| list.pressed(key));
            self.fold(key, !open, cx);
        } else if matches!(row.kind, Kind::Failed(_)) {
            self.fix(key, window, cx);
        } else if let Kind::Object(obj) = row.kind {
            if matches!(obj.kind, DbObjectKind::Table | DbObjectKind::View | DbObjectKind::MaterializedView) {
                let target = TableTarget {
                    connection_id: obj.id,
                    database: obj.database,
                    schema: obj.schema,
                    object: DbIdent { name: obj.name.exact, display: obj.name.shown.to_string() },
                    kind: obj.kind,
                };
                cx.emit(TreeEvent::OpenTable(target));
            }
        }
    }

    pub(super) fn fix(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Kind::Failed(failed)) = self.row(key).map(|row| row.kind) else { return };
        self.notices.remove(&self.workspace.0);
        let workspace = self.workspace.0.clone();
        let Some(node) = failed.node else {
            return self.store.update(cx, |store, cx| store.read_list(&workspace, cx));
        };
        if failed.fix != Fix::Edit {
            // The failed row goes while the node is read again: the keyboard stays on the node, not on what follows it.
            self.select(node_key(&node), Some(node.id().to_owned()), cx);
        }
        match failed.fix {
            Fix::Retry => self.store.update(cx, |store, cx| store.open(&workspace, &node, cx)),
            Fix::Edit => cx.emit(TreeEvent::Edit(node.id().to_owned())),
            Fix::Password => self.ask_password(node.id(), window, cx),
        }
    }

    fn ask_password(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state();
        let Some(record) = state.detailed(&self.workspace.0, id).cloned() else { return };
        password::ask(self.store.clone(), cx.weak_entity(), self.workspace.0.clone(), record, window, cx);
    }

    pub(super) fn open_menu(&mut self, key: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(key) else { return };
        let withheld = self.store.read(cx).state().is_withheld(&self.workspace.0);
        let entries = menu::entries(&row, withheld);
        let (tree, workspace) = (cx.weak_entity(), self.workspace.0.clone());
        let pick = move |id: &SharedString, window: &mut Window, cx: &mut gpui::App| {
            tree.update(cx, |tree, cx| {
                // The menu of one workspace acts on nothing of another.
                if tree.workspace.0 == workspace {
                    tree.picked(id, &row, window, cx);
                }
            })
            .ok();
        };
        self.menu.update(cx, |menu, cx| menu.open(at, entries, pick, window, cx));
    }

    fn picked(&mut self, action: &str, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.notices.remove(&self.workspace.0);
        let connection = row.connection_id().map(str::to_owned);
        match (action, connection) {
            (menu::COPY_NAME, _) => {
                if let Some(name) = row.exact_name() {
                    copy_text(name, cx);
                }
            }
            (menu::REFRESH, _) => {
                if let Some(node) = row.node() {
                    let workspace = self.workspace.0.clone();
                    self.store.update(cx, |store, cx| store.refresh(&workspace, &node, cx));
                }
            }
            (menu::EDIT, Some(id)) => cx.emit(TreeEvent::Edit(id)),
            (menu::DUPLICATE, Some(id)) => cx.emit(TreeEvent::Duplicate(id)),
            (menu::DELETE, Some(id)) => self.confirm_delete(id, window, cx),
            _ => {}
        }
    }

    fn confirm_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // A menu does not stay on a row that may be gone: the delete is of the connection it was opened on.
        let node = DbNodeKey::Connection { id };
        let state = self.store.read(cx).state();
        let Some(record) = state.connection(&self.workspace.0, node.id()).and_then(|read| read.value()) else { return };
        let (name, workspace) = (record.name.clone(), self.workspace.0.clone());
        let tree = cx.weak_entity();
        let delete = move |cx: &mut gpui::App| {
            let sent = tree.update(cx, |tree, cx| {
                let sent = tree.store.update(cx, |store, cx| store.delete(&workspace, node.id(), cx));
                sent.map(|ticket| {
                    tree.writes.insert(ticket, workspace.clone());
                })
            });
            sent.unwrap_or(Ok(()))
        };
        ask_delete(&name, delete, window, cx);
    }
}
