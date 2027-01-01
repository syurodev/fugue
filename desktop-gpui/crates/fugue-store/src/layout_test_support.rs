//! A stored layout with no link behind it, for the tests of the app: the read that is still to answer, and its answers.

use gpui::Context;

use super::LayoutStore;
use crate::layout_sync::{Failure, LayoutSync, Loaded};

impl LayoutStore {
    /// The store of a window whose stored layout the host has not answered yet.
    pub fn await_stored(&mut self, cx: &mut Context<Self>) {
        (self.awaited, self.sync) = (true, LayoutSync::new());
        self.sync.connected();
        cx.notify();
    }

    /// The host's answer to that read: nothing is stored.
    pub fn report_nothing_stored(&mut self, cx: &mut Context<Self>) {
        let nothing = Loaded { revision: 0, document: Vec::new(), higher_schema: false };
        let generation = self.sync.generation();
        self.sync.loaded(generation, Ok(nothing));
        cx.notify();
    }

    /// The read failed for a reason that changes nothing by asking again.
    pub fn report_read_failed(&mut self, cx: &mut Context<Self>) {
        let generation = self.sync.generation();
        self.sync.loaded(generation, Err(Failure::Permanent));
        cx.notify();
    }
}
