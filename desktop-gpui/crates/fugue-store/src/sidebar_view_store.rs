//! The store's side of the sidebar's view (FUG-693): the menu's choice is shown at once and kept with the app's
//! preferences, and what the preferences hold is followed.

use fugue_hostlink::SidebarView;
use gpui::Context;

use crate::store::SessionStore;

impl SessionStore {
    /// The person chose a view in the menu.
    pub fn set_sidebar_view(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        self.preferences.update(cx, |preferences, cx| preferences.set_sidebar_view(view, cx));
        self.show_sidebar_view(view, cx);
    }

    /// The preferences were read or stored: the tree shows what they say, when they can be trusted.
    pub(crate) fn follow_sidebar_view(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.preferences.read(cx).state().sidebar_view() {
            self.show_sidebar_view(view, cx);
        }
    }

    fn show_sidebar_view(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        let reads = self.tree.set_view(view);
        self.reads(reads, cx);
        cx.notify();
    }

    /// A tree that goes holds nothing any more.
    pub fn tree_let_go(&mut self, view: u64, cx: &mut Context<Self>) {
        self.tree_hold((view, false), false, cx);
        self.tree_hold((view, true), false, cx);
    }

    /// See `TreeState::hold`.
    pub fn tree_hold(&mut self, holder: (u64, bool), on: bool, cx: &mut Context<Self>) {
        let rev = self.tree.rev();
        self.tree.hold(holder, on);
        if self.tree.rev() != rev {
            cx.notify();
        }
    }
}
