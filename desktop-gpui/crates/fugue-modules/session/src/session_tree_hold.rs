//! What holds the order of the sidebar's list by last activity still (FUG-693): the pointer over the tree, and the
//! keyboard in it. The store keeps who holds it; a tree that goes, or is put away, lets go.

use fugue_store::SessionStore;
use gpui::{Context, Entity, FocusHandle, Window};

use crate::session_tree_view::SessionTreeView;

impl SessionTreeView {
    /// Follows the keyboard into and out of the tree, and lets go of both when the view is dropped.
    pub(crate) fn watch_hold(store: &Entity<SessionStore>, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_focus_in(focus, window, |this, _, cx| this.hold(true, true, cx)).detach();
        cx.on_focus_out(focus, window, |this, _, _, cx| this.hold(true, false, cx)).detach();
        let store = store.clone();
        let id = cx.entity_id().as_u64();
        cx.on_release(move |_, cx| store.update(cx, |store, cx| store.tree_let_go(id, cx))).detach();
    }

    /// The pointer (`keyboard` false) or the keyboard came to the tree or left it.
    pub(crate) fn hold(&mut self, keyboard: bool, on: bool, cx: &mut Context<Self>) {
        let id = cx.entity_id().as_u64();
        self.store.update(cx, |store, cx| store.tree_hold((id, keyboard), on, cx));
    }
}
