//! The Stop button. It is tracked apart from the text writes of `composer_write.rs`: a send or steer the host is slow
//! with, or repeats, must not take Stop away.

use fugue_hostlink::{ComposerCommand, RpcFailure};

use crate::composer_model::{ComposerState, Effect, Op, Target};
use crate::composer_words::without_message;

impl ComposerState {
    /// The Stop button. `None` when no turn runs or a Stop is on its way.
    pub fn interrupt(&mut self, fresh: &str) -> Option<ComposerCommand> {
        let Target::Session(id) = self.target.clone() else { return None };
        if !self.working() || !self.stops.insert(id.clone()) {
            return None;
        }
        self.error = None;
        self.note = None;
        Some(ComposerCommand::Interrupt { command_id: fresh.to_owned(), session_id: id })
    }

    /// A Stop of the shown session is on its way.
    pub fn stopping(&self) -> bool {
        self.busy_with(Op::Interrupt)
    }

    pub(crate) fn on_stopped(&mut self, session_id: &str, result: Result<(), RpcFailure>) -> Effect {
        let mut effect = Effect::default();
        if !self.stops.remove(session_id) {
            return effect;
        }
        match result {
            // What changed is read at once; the topic's signal would come anyway, a moment later.
            Ok(()) if self.target == Target::Session(session_id.to_owned()) => effect.commands = self.signal(),
            Ok(()) => {}
            Err(failure) => {
                self.said = None;
                self.error = Some((session_id.to_owned(), without_message(&failure.code).to_owned()));
            }
        }
        effect
    }
}
