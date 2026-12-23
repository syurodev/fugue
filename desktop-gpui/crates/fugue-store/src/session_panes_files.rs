//! The files of composers that no pane shows (FUG-580): bounded in bytes, and dropped with their session.

use gpui::Context;

use super::Panes;
use crate::attach_model::Tray;
use crate::store::SessionStore;

/// The most bytes of files kept for sessions that have no pane.
const MAX_KEPT_FILE_BYTES: usize = 100 * 1024 * 1024;

impl Panes {
    /// The oldest give their files up first.
    pub(super) fn bound_files(&mut self) {
        let mut held: usize = self.handoffs.iter().map(|(_, h)| h.files.held_bytes()).sum();
        for (_, kept) in &mut self.handoffs {
            if held <= MAX_KEPT_FILE_BYTES {
                break;
            }
            held -= kept.files.held_bytes();
            kept.files = Tray::default();
        }
    }

    /// A session the host no longer lists keeps no files anywhere.
    pub(crate) fn forget_files(&mut self, id: &str, cx: &mut Context<SessionStore>) {
        for (_, handoff) in self.handoffs.iter_mut().filter(|(held, _)| held == id) {
            handoff.files = Tray::default();
        }
        let shown = self.get(id).map(|pane| pane.composer.clone());
        let retiring = self.retiring.iter().filter(|(held, _)| held == id).map(|(_, composer)| composer.clone());
        for composer in shown.into_iter().chain(retiring.collect::<Vec<_>>()) {
            composer.update(cx, |c, cx| c.drop_files(id, cx));
        }
    }
}
