//! One store per slot that shows a subagent run (FUG-712). The pane's store reads the session's list, once however many
//! slots there are, and hands it on; each slot's store reads its own run, and keeps its own place and folds. A slot store
//! is held by its slot alone: once that is closed, nothing is read for it.

use gpui::prelude::*;
use gpui::{Context, Entity};

use super::SubagentsStore;
use crate::subagents_model::SubagentsState;

impl SubagentsStore {
    /// The store of one more slot of this session.
    pub fn follow(&mut self, cx: &mut Context<Self>) -> Entity<Self> {
        let (host, state, scope) = (self.host.clone(), SubagentsState::follower_of(&self.state), self.scope.clone());
        let source = cx.entity().downgrade();
        let follower = cx.new(|cx| {
            let mut store = Self::of(host, state, cx);
            store.source = Some(source);
            store.set_image_scope(scope.0, scope.1, cx);
            store
        });
        self.followers.push(follower.downgrade());
        follower
    }

    /// The slot stores still held; the others are forgotten.
    pub(super) fn held_followers(&mut self) -> Vec<Entity<Self>> {
        self.followers.retain(|follower| follower.upgrade().is_some());
        self.followers.iter().filter_map(|follower| follower.upgrade()).collect()
    }

    pub(super) fn each_follower(&mut self, cx: &mut Context<Self>, mut run: impl FnMut(&mut Self, &mut Context<Self>)) {
        for follower in self.held_followers() {
            follower.update(cx, &mut run);
        }
    }

    pub(super) fn follower_that(&mut self, cx: &Context<Self>, is: impl Fn(&Self) -> bool) -> Option<Entity<Self>> {
        self.held_followers().into_iter().find(|follower| is(follower.read(cx)))
    }

    pub(super) fn hand_on_list(&mut self, cx: &mut Context<Self>) {
        for follower in self.held_followers() {
            let source = &self.state;
            follower.update(cx, |store, cx| {
                let reads = store.state.take_list(source);
                store.send(reads);
                cx.notify();
            });
        }
    }

    /// The link came back: the list, and every slot's run, are asked for again.
    pub(crate) fn reconnected(&mut self, cx: &mut Context<Self>) {
        let reads = self.state.reask();
        self.send(reads);
        cx.notify();
        for follower in self.held_followers() {
            follower.update(cx, |store, cx| {
                let reads = store.state.reask();
                store.send(reads);
                cx.notify();
            });
        }
    }

    /// How many slot stores follow runs of this session now.
    #[cfg(any(test, feature = "test-support"))]
    pub fn followers(&mut self) -> usize {
        self.held_followers().len()
    }

    /// Answers the last read of rows with a failure, as a host that could not serve it does.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_rows(&mut self, cx: &mut Context<Self>) {
        use crate::subagents_model::SubagentsRead;
        let Some(SubagentsRead::Rows { session_id, subagent_item_id, before_sequence, tag }) = self.sent.pop() else { return };
        let result = Err(Default::default());
        self.apply(fugue_hostlink::SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result }, cx);
    }

    /// What was sent since the last call.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_sent(&mut self) -> Vec<crate::subagents_model::SubagentsRead> {
        std::mem::take(&mut self.sent)
    }
}

#[cfg(test)]
#[path = "subagents_followers_tests.rs"]
mod tests;
