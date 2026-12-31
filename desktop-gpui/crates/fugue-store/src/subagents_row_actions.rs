//! What a press on one of a run's rows does (FUG-654): the same as in the session's transcript, on this list.

use fugue_hostlink::RowsUpdate;
use gpui::Context;

use super::SubagentsStore;
use crate::rows_model::Read;

impl SubagentsStore {
    pub(super) fn ask(&mut self, reads: Vec<Read>) {
        let reads = self.state.row_reads(reads);
        self.send(reads);
    }

    /// Takes the answer to a read of the run's rows; gives back one the session's transcript asked for.
    pub(crate) fn claim_rows(&mut self, update: RowsUpdate, cx: &mut Context<Self>) -> Option<RowsUpdate> {
        if !self.state.claims(&update) {
            // Two slots, of two windows, may wait for the same detail: the first takes the first answer.
            let waits = |store: &mut Self, _: &mut Context<Self>| store.state.claims(&update);
            let Some(follower) = self.held_followers().into_iter().find(|follower| follower.update(cx, waits)) else {
                return Some(update);
            };
            follower.update(cx, |store, cx| store.take_row(update, cx));
            return None;
        }
        self.take_row(update, cx);
        None
    }

    /// Applies an answer this store's own `claims` took.
    fn take_row(&mut self, update: RowsUpdate, cx: &mut Context<Self>) {
        let (change, reads) = self.state.on_row_update(update);
        let held = self.hold.pin(&self.scroller, cx);
        for ix in self.state.detail_rows().rows_naming(&change.touched) {
            self.scroller.update(cx, |s, cx| s.remeasure_items(ix..ix + 1, cx));
        }
        if held {
            self.hold.moved(&self.scroller, cx);
        }
        self.send(reads);
        cx.notify();
    }

    pub fn show_more(&mut self, item_id: &str, cx: &mut Context<Self>) {
        self.hold_view(cx);
        let reads = self.state.detail_rows_mut().show_more(item_id);
        self.ask(reads);
    }

    pub fn request_full_detail(&mut self, item_id: &str, cx: &mut Context<Self>) {
        self.hold_view(cx);
        let reads = self.state.detail_rows_mut().request_detail(item_id, true);
        self.ask(reads);
        cx.notify();
    }

    pub fn toggle_detail_wrap(&mut self, item_id: &str, ix: usize, cx: &mut Context<Self>) {
        self.state.detail_rows_mut().detail_cache_mut().toggle_wrap(item_id);
        self.row_changed(ix, cx);
    }

    pub fn toggle_detail_table_raw(&mut self, item_id: &str, ix: usize, cx: &mut Context<Self>) {
        self.state.detail_rows_mut().detail_cache_mut().toggle_table_raw(item_id);
        self.row_changed(ix, cx);
    }

    pub fn toggle_detail_mcp_details(&mut self, item_id: &str, ix: usize, cx: &mut Context<Self>) {
        self.state.detail_rows_mut().detail_cache_mut().toggle_mcp_details(item_id);
        self.row_changed(ix, cx);
    }

    fn row_changed(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.state.detail_rows_mut().keep_open_at(ix);
        self.hold.toggled(ix, true, &self.scroller, cx);
        cx.notify();
    }

    /// The workspace and root local images are read in.
    pub fn set_image_scope(&mut self, workspace_id: String, root_name: String, cx: &mut Context<Self>) {
        self.each_follower(cx, |store, cx| store.set_image_scope(workspace_id.clone(), root_name.clone(), cx));
        self.scope = (workspace_id.clone(), root_name.clone());
        self.state.detail_rows_mut().set_image_scope(workspace_id, root_name);
    }

    pub fn request_local_image(&mut self, item_id: &str, path: &str) {
        let reads = self.state.detail_rows_mut().request_local_image(item_id, path);
        self.ask(reads);
    }

    /// Must be called only from the user's click (FUG-549).
    pub fn request_remote_image(&mut self, item_id: &str, src: &str, cx: &mut Context<Self>) {
        self.hold_view(cx);
        let reads = self.state.detail_rows_mut().request_remote_image(item_id, src);
        self.ask(reads);
        cx.notify();
    }
}
