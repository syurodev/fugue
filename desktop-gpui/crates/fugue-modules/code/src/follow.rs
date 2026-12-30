//! The links of the document in view (FUG-496) and its open in another program: the host is asked what one means.

use fugue_store::{CodeUpdate, LinkVerdict};
use gpui::Context;
use ui_kit::{open_approved, reveal, HostApproval, LocalPath};

use crate::slot::{CodeAction, CodeSlot};
use crate::words;

impl CodeSlot {
    /// Asks the host what a link written in the file in view means.
    pub(crate) fn follow(&mut self, destination: &str, cx: &mut Context<Self>) {
        self.notice = None;
        self.store.read(cx).send_code(self.reads.follow(destination));
        cx.notify();
    }

    /// Asks the host again before the file in view is handed to the system.
    pub(crate) fn open_file(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.store.read(cx).send_code(self.reads.check());
        cx.notify();
    }

    /// The host's word on a link or on an open, taken only while the file it stands in is still in view.
    pub(crate) fn followed(&mut self, update: &CodeUpdate, cx: &mut Context<Self>) {
        let (CodeUpdate::Followed { at, .. } | CodeUpdate::Checked { at, .. }) = update else { return };
        // A late answer for a slot that was closed or locked since leads nowhere.
        let asked = (at.workspace_id.clone(), at.root.clone(), at.path.clone());
        if !self.open || self.locked || self.active_key() != Some(asked) {
            return;
        }
        if let CodeUpdate::Checked { result, .. } = update {
            match words::after_check(result.as_ref().ok().map(|read| &**read)) {
                words::AfterCheck::Open(path) => {
                    if let Some(local) = LocalPath::new(path) {
                        open_approved(HostApproval::host_said_open(local), cx);
                    }
                }
                words::AfterCheck::Reveal(path) => {
                    if let Some(local) = LocalPath::new(path) {
                        reveal(&local, cx);
                    }
                }
                words::AfterCheck::Nothing => self.notice = Some("This file cannot be opened now.".into()),
            }
            cx.notify();
            return;
        }
        let CodeUpdate::Followed { result, .. } = update else { return };
        match result {
            Ok(LinkVerdict::Web(url)) => fugue_docview::open_web(url, cx),
            Ok(LinkVerdict::File { path, line, line_end }) => {
                cx.emit(CodeAction::Open { path: path.clone(), line: *line, line_end: *line_end });
            }
            Ok(LinkVerdict::Anchor) => self.notice = Some("Jumping inside a document is not supported yet.".into()),
            Ok(LinkVerdict::Refused(why)) => self.notice = Some(why.clone().into()),
            Err(_) => self.notice = Some("This link cannot be opened now.".into()),
        }
    }
}
