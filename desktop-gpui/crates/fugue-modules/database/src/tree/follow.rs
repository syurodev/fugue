//! What the tree does when the store says something on its own: its own writes' answers, a connection that is gone
//! from under the selection, and what a lost host leaves to be asked again.

use fugue_store::{DatabaseEvent, DatabaseStore, DbNodeKey, DbStatus};
use gpui::{App, Context, Entity, SharedString};

use super::row::Row;
use super::{neighbour, DatabaseTree};
use crate::engines::engine;

impl DatabaseTree {
    /// Where the selection goes when its connection is gone from the workspace: the neighbour's row.
    pub(super) fn heir(&mut self, next: &[Row], cx: &App) -> Option<(SharedString, String)> {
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

    pub(super) fn told(&mut self, _: Entity<DatabaseStore>, event: &DatabaseEvent, cx: &mut Context<Self>) {
        match event {
            // Of the tree's own writes, only a failure has something to say, over the workspace it was sent from;
            // the answer drops the ticket either way.
            DatabaseEvent::Settled { ticket, result, .. } => {
                if let (Some(workspace), Err(failure)) = (self.writes.remove(ticket), result) {
                    self.notices.insert(workspace, failure.message.into());
                    cx.notify();
                }
            }
            // The host is back.
            DatabaseEvent::Available => self.reopen_lost(cx),
            _ => {}
        }
    }

    /// Asks again for what is open and was lost with the host: also what the filter hides now. What lies under a
    /// closed node is left alone, as nothing of it is on screen.
    pub(super) fn reopen_lost(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let workspace = self.workspace.0.clone();
        let state = self.store.read(cx).state();
        // An engine with no level of databases has no such node to be open.
        let levelled = |id: &str| {
            let record = state.connection(&workspace, id).and_then(|read| read.value());
            record.is_none_or(|record| engine(record.engine).database_level)
        };
        let unfolded = |node: &&DbNodeKey| {
            let above = std::iter::successors(node.parent(), DbNodeKey::parent);
            above.filter(|up| levelled(up.id()) || !matches!(up, DbNodeKey::Database { .. })).all(|up| state.is_open(&workspace, &up))
        };
        let lost = |node: &&DbNodeKey| {
            let status = state.node_status(&workspace, node);
            matches!(status, DbStatus::Failed(failure) if failure.code == "unavailable" || failure.code.is_empty())
        };
        let again: Vec<DbNodeKey> = state.open_nodes(&workspace).filter(lost).filter(unfolded).cloned().collect();
        self.store.update(cx, |store, cx| {
            for node in &again {
                store.open(&workspace, node, cx);
            }
        });
    }
}
