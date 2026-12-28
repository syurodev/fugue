//! What holds the order of the sidebar's list by last activity still (FUG-693): the pointer while it moves over the
//! tree, and the keyboard just after a key in it. The store keeps who holds it and ends a hold that is not renewed;
//! a tree that goes, or is put away, lets go.

use fugue_store::SessionStore;
use gpui::{Context, Entity, FocusHandle, Window};

use crate::session_tree_view::SessionTreeView;

impl SessionTreeView {
    /// Follows the keyboard out of the tree (the focus alone holds nothing), and lets go of both holds when the view
    /// is dropped.
    pub(crate) fn watch_hold(store: &Entity<SessionStore>, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_focus_out(focus, window, |this, _, _, cx| this.hold(true, false, cx)).detach();
        let store = store.clone();
        let id = cx.entity_id().as_u64();
        cx.on_release(move |_, cx| store.update(cx, |store, cx| store.tree_let_go(id, cx))).detach();
    }

    /// The pointer (`keyboard` false) or the keyboard is at work in the tree, or left it.
    pub(crate) fn hold(&mut self, keyboard: bool, on: bool, cx: &mut Context<Self>) {
        let id = cx.entity_id().as_u64();
        self.store.update(cx, |store, cx| store.tree_hold((id, keyboard), on, cx));
    }
}
