//! What the store tells every pane when the vault or the link changes: what is read behind a lock goes, and nothing
//! is shown as running while that may be untrue (FUG-706).

use gpui::Context;

use super::Panes;
use crate::store::SessionStore;

impl Panes {
    /// The link to the host went down or came back: what a pane says is running may be stale while it is down.
    pub(crate) fn set_offline(&mut self, offline: bool, cx: &mut Context<SessionStore>) {
        self.offline = offline;
        for (_, pane) in self.distinct_panes() {
            pane.transcript.update(cx, |t, cx| t.set_offline(offline, cx));
        }
    }

    /// The vault locked or unlocked: wipe cached images and subagents on lock, read what was held back on unlock.
    pub(crate) fn set_vault_locked(&self, locked: bool, cx: &mut Context<SessionStore>) {
        for (_, pane) in self.distinct_panes() {
            pane.transcript.update(cx, |t, cx| {
                t.hush_vault(locked, cx);
                t.set_vault_locked(locked, cx);
            });
            pane.subagents.update(cx, |s, cx| s.set_vault_locked(locked, cx));
            pane.composer.update(cx, |c, cx| c.set_vault_locked(locked, cx));
        }
        // A composer let go mid-write still holds what was read and any sign-in.
        for (_, composer) in &self.retiring {
            composer.update(cx, |c, cx| c.set_vault_locked(locked, cx));
        }
    }
}
