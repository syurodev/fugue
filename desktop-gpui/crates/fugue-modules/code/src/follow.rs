//! The links of the document in view (FUG-496): the host is asked what one means, and a `#name` is gone to once the
//! pieces of its document are there.

use fugue_store::{CodeUpdate, LinkVerdict};
use gpui::{Context, SharedString};
use ui_kit::{open_approved, reveal, HostApproval, LocalPath};

use crate::slot::{CodeAction, CodeSlot, TabKey};
use crate::words;

const NOT_FOUND: &str = "This heading was not found.";

/// A `#name` not gone to yet.
pub(crate) struct Aim {
    name: String,
    /// The tab the link was pressed in.
    from: TabKey,
    /// What that tab was called before the host spelled its file another way.
    called: Option<TabKey>,
    /// The file it leads to; `None` for the one it stands in.
    path: Option<String>,
}

impl CodeSlot {
    /// Asks the host what a link written in the file in view means.
    pub(crate) fn follow(&mut self, destination: &str, cx: &mut Context<Self>) {
        (self.notice, self.aim) = (None, None);
        self.store.read(cx).send_code(self.reads.follow(destination));
        cx.notify();
    }

    /// Goes to the `#name` in the file in view once it is read, for a link pressed outside the slot. Without one, a name
    /// still waited for is dropped: the last press is the one that counts.
    pub fn go_to(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.notice = None;
        self.aim = name.zip(self.active_key()).map(|(name, from)| Aim { name, from, called: None, path: None });
        cx.notify();
    }

    /// The name not gone to yet.
    pub fn seeking(&self) -> Option<&str> {
        self.aim.as_ref().map(|aim| aim.name.as_str())
    }

    /// A name is no longer waited for once the slot is shut or locked, another workspace is shown, or the person is
    /// back at the tab the link was pressed in before its file was read.
    pub(crate) fn aim_after(&mut self, was: Option<&TabKey>, now: Option<&TabKey>) {
        let Some(aim) = &self.aim else { return };
        // The tab taking its new name is not a way back to it.
        let back = was.is_some_and(|was| *was != aim.from && aim.called.as_ref() != Some(was)) && now == Some(&aim.from);
        if !self.open || self.locked || back || now.is_none_or(|now| now.0 != aim.from.0) {
            self.aim = None;
        }
    }

    /// The host spells the file of `from` another way: a name waited for there is waited for under it.
    pub(crate) fn aim_renamed(&mut self, from: &TabKey, to: &TabKey) {
        let Some(aim) = &mut self.aim else { return };
        if aim.from == *from {
            aim.called = Some(std::mem::replace(&mut aim.from, to.clone()));
        }
        if aim.path.as_ref() == Some(&from.2) {
            aim.path = Some(to.2.clone());
        }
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
        if !self.open || self.locked || self.active_key().as_ref() != Some(&asked) {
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
        let CodeUpdate::Followed { destination, result, .. } = update else { return };
        let name = fugue_docview::fragment(destination);
        match result {
            Ok(LinkVerdict::Web(url)) => fugue_docview::open_web(url, cx),
            Ok(LinkVerdict::File { path, line, line_end }) => {
                if line.is_none() {
                    self.aim = name.map(|name| Aim { name, from: asked, called: None, path: Some(path.clone()) });
                }
                cx.emit(CodeAction::Open { path: path.clone(), line: *line, line_end: *line_end });
                // A heading is found in the document as it is read, so a tab left in its source is turned back.
                if self.aim.is_some() {
                    cx.emit(CodeAction::Source(false));
                }
            }
            Ok(LinkVerdict::Anchor) => self.aim = name.map(|name| Aim { name, from: asked, called: None, path: None }),
            Ok(LinkVerdict::Refused(why)) => self.notice = Some(why.clone().into()),
            Err(_) => self.notice = Some("This link cannot be opened now.".into()),
        }
        cx.notify();
    }

    /// Before the page of `key` is drawn: goes to the name asked for, once this is its document and it is read.
    pub(crate) fn seek(&mut self, key: &TabKey, cx: &mut Context<Self>) {
        let Some(aim) = &self.aim else { return };
        let shown = self.reads.shown().map(|read| read.resolved_path.as_str());
        let elsewhere = match aim.path.as_deref() {
            Some(path) => shown != Some(path) && key.2 != path,
            None => *key != aim.from,
        };
        if elsewhere {
            // Still where the link was pressed: the other file is on its way.
            if *key != aim.from {
                self.aim = None;
            }
            return;
        }
        self.sought += 1;
        // Counted down from the top, apart from the jumps the grid numbers.
        let Some(found) = self.readings.get_mut(key).and_then(|page| page.seek(&aim.name, u64::MAX - self.sought)) else {
            return;
        };
        self.aim = None;
        if !found {
            let slot = cx.weak_entity();
            cx.defer(move |cx| {
                slot.update(cx, |slot, cx| {
                    slot.notice = Some(SharedString::from(NOT_FOUND));
                    cx.notify();
                })
                .ok();
            });
        }
    }
}
