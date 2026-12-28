//! The files of composers that no pane shows (FUG-580): bounded in bytes, and dropped with their session. Only files
//! are given up: long pastes (FUG-581) stay.

use gpui::Context;

use super::Panes;
use crate::composer_library::forget_late;
use crate::composer_model::Handoff;
use crate::store::SessionStore;

/// The most bytes of files kept for sessions that have no pane.
const MAX_KEPT_FILE_BYTES: usize = 100 * 1024 * 1024;

impl Panes {
    /// The oldest give their files up first.
    pub(super) fn bound_files(&mut self) {
        bound(&mut self.handoffs, MAX_KEPT_FILE_BYTES);
    }

    /// A session the host no longer lists keeps no files anywhere.
    pub(crate) fn forget_files(&mut self, id: &str, cx: &mut Context<SessionStore>) {
        forget_late(vec![id.to_owned()], cx);
        for (_, handoff) in self.handoffs.iter_mut().filter(|(held, _)| held == id) {
            handoff.files = handoff.files.without_files();
        }
        let shown = self.get(id).map(|pane| pane.composer.clone());
        let retiring = self.retiring.iter().filter(|(held, _)| held == id).map(|(_, composer)| composer.clone());
        for composer in shown.into_iter().chain(retiring.collect::<Vec<_>>()) {
            composer.update(cx, |c, cx| c.drop_files(id, cx));
        }
    }
}

/// Lets the files of the oldest entries go until at most `limit` bytes are held. Each says so.
fn bound(handoffs: &mut [(String, Handoff)], limit: usize) {
    let mut held: usize = handoffs.iter().map(|(_, h)| h.files.held_bytes()).sum();
    for (_, kept) in handoffs {
        if held <= limit {
            break;
        }
        let bytes = kept.files.held_bytes();
        if bytes > 0 {
            held -= bytes;
            kept.files = kept.files.let_go();
        }
    }
}

#[cfg(test)]
#[path = "session_panes_files_tests.rs"]
mod tests;
