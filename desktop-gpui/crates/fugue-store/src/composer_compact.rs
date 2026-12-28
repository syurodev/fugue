//! The context panel's Compact. The host says whether it is offered and why it cannot be pressed; this keeps one press
//! from sending twice. The text and files of the input are no part of it: nothing here reads or clears them.

use fugue_hostlink::ComposerCommand;
use gpui::Context;

use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Op, Target};

const COMPACTING: &str = "Asking for the compaction…";
const BUSY: &str = "Wait for the last request to finish.";

impl ComposerState {
    /// `None`: no Compact for what is shown. `Some(None)`: it can be pressed. `Some(Some(why))`: it cannot, and why.
    pub fn compaction(&self) -> Option<Option<&str>> {
        let host = self.host.as_ref().filter(|h| matches!(self.target, Target::Session(_)) && !h.stopped)?;
        let why = host.compaction.as_deref()?;
        Some(if self.busy_with(Op::Compact) {
            Some(COMPACTING)
        } else if !why.is_empty() {
            Some(why)
        } else {
            self.busy().then_some(BUSY)
        })
    }

    /// The press. `None` when it cannot be pressed, so a second click sends nothing.
    pub fn compact(&mut self, fresh: &str) -> Option<ComposerCommand> {
        if self.compaction() != Some(None) {
            return None;
        }
        let command =
            self.session_write(Op::Compact, fresh, |command_id, session_id| ComposerCommand::Compact { command_id, session_id })?;
        self.hold_call(&self.key()?, &command);
        Some(command)
    }
}

impl ComposerStore {
    /// True when a request left (or the demo answered it).
    pub fn compact(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(command) = self.state.compact(&uuid::Uuid::new_v4().to_string()) else { return false };
        self.send(command, cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
#[path = "composer_compact_tests.rs"]
mod tests;
