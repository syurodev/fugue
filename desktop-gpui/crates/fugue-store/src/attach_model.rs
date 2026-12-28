//! The files a composer holds for one draft key (FUG-580), and every transition on them. No GPUI, no IO: a file is
//! asked about by name and size, read only once the host accepted it, and sent only when nothing is still pending.
//!
//! The host decides what is accepted and words the refusal (`CheckAttachments`); nothing here judges a type or a
//! limit, except the bound on how many files one question names.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use bytes::Bytes;
use fugue_hostlink::{FileCandidate, FileKind, FileVerdict, Upload, VendorKind, MAX_CHECK_FILES};
use gpui::RenderImage;

use crate::composer_paste::Paste;

pub(crate) const TOO_MANY: &str = "Too many files at once. Add them a few at a time.";
pub(crate) const CHECK_FAILED: &str = "Could not check the files with the host. Add them again.";
pub(crate) const NOT_CARRIED: &str = "A file was not attached. Add it again.";
pub(crate) const LET_GO: &str = "The attached files were let go to save memory. Add them again.";
pub(crate) const RECHECK_FAILED: &str = "Could not check the attached files again for this agent.";

/// A number that never repeats in this process: an item's or a check's.
pub(crate) fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Where the bytes of a file are until they are read: the handle that was checked, or a pasted image.
#[derive(Clone)]
pub enum FileSource {
    File(Arc<std::fs::File>),
    Memory(Bytes),
}

/// What is known of one file the user added, before the host is asked.
pub struct Offered {
    pub name: String,
    pub media_type: String,
    pub size: u64,
    pub source: FileSource,
}

/// One file of a composer.
#[derive(Clone)]
pub struct Attached {
    pub id: u64,
    /// The host's sanitised name once accepted.
    pub name: String,
    pub media_type: String,
    pub kind: FileKind,
    pub size: u64,
    accepted: bool,
    source: Option<FileSource>,
    data: Option<Bytes>,
    pub thumb: Option<Arc<RenderImage>>,
    /// The host's words when it refuses this file for the current vendor.
    pub refusal: Option<String>,
}

/// What a chip says about its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Checking,
    Reading,
    Ready,
    Refused,
}

impl Attached {
    pub fn state(&self) -> FileState {
        match (&self.refusal, self.accepted, &self.data) {
            (Some(_), _, _) => FileState::Refused,
            (None, false, _) => FileState::Checking,
            (None, true, None) => FileState::Reading,
            (None, true, Some(_)) => FileState::Ready,
        }
    }
}

/// An accepted file to read.
pub struct ReadJob {
    pub id: u64,
    pub name: String,
    pub media_type: String,
    pub kind: FileKind,
    pub size: u64,
    pub source: FileSource,
}

/// The bytes of a read file and, for an image, its thumbnail.
pub struct ReadFile {
    pub data: Bytes,
    pub thumb: Option<Arc<RenderImage>>,
}

#[derive(Clone)]
struct Check {
    ticket: u64,
    vendor: VendorKind,
    ids: Vec<u64>,
}

#[derive(Clone, Default)]
pub struct Tray {
    items: Vec<Attached>,
    /// Long pastes of the same draft (`composer_paste.rs`).
    pastes: Vec<Paste>,
    /// Gestures whose files are still being opened.
    preparing: usize,
    notice: Option<String>,
    /// The vendor the verdicts were asked for.
    vendor: Option<VendorKind>,
    check: Option<Check>,
}

// Names and bytes are the user's own data: neither is shown.
impl std::fmt::Debug for Tray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tray").field("files", &self.items.len()).field("preparing", &self.preparing).finish_non_exhaustive()
    }
}

/// Two trays are the same when they hold the same files: an item never changes under its id.
impl PartialEq for Tray {
    fn eq(&self, other: &Self) -> bool {
        self.ids() == other.ids()
    }
}
impl Eq for Tray {}

impl Tray {
    pub fn items(&self) -> &[Attached] {
        &self.items
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn ids(&self) -> Vec<u64> {
        self.items.iter().map(|i| i.id).chain(self.pastes.iter().map(|p| p.id)).collect()
    }

    pub fn pastes(&self) -> &[Paste] {
        &self.pastes
    }

    pub(crate) fn push_paste(&mut self, paste: Paste) {
        self.pastes.push(paste);
        self.notice = None;
    }

    /// Nothing held and nothing on the way: the tray can be forgotten.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.pastes.is_empty() && self.preparing == 0 && self.notice.is_none()
    }

    /// Something is still being opened, checked or read.
    pub fn pending(&self) -> bool {
        self.preparing > 0
            || self.check.is_some()
            || self.items.iter().any(|i| matches!(i.state(), FileState::Reading | FileState::Checking))
    }

    /// The bytes held, for the bound on what is kept for sessions that are not shown.
    pub fn held_bytes(&self) -> usize {
        self.items.iter().filter_map(|i| i.data.as_ref()).map(Bytes::len).sum()
    }

    /// Why nothing may be sent now, in words for the user.
    pub fn block(&self) -> Option<String> {
        if let Some(refused) = self.items.iter().find_map(|i| i.refusal.clone()) {
            return Some(refused);
        }
        let checking = self.preparing > 0 || self.check.is_some() || self.items.iter().any(|i| i.state() == FileState::Checking);
        if checking {
            Some("Checking files\u{2026}".to_owned())
        } else if self.items.iter().any(|i| i.state() == FileState::Reading) {
            Some("Reading files\u{2026}".to_owned())
        } else {
            None
        }
    }

    /// A gesture's files are being opened.
    pub fn prepare(&mut self) {
        self.preparing += 1;
        self.notice = None;
    }

    /// They are open, or could not be; the first refusal is shown.
    pub fn offered(&mut self, files: Vec<Result<Offered, String>>) {
        self.preparing = self.preparing.saturating_sub(1);
        for file in files {
            match file {
                Err(why) => self.say(why),
                Ok(_) if self.items.len() >= MAX_CHECK_FILES => self.say(TOO_MANY.to_owned()),
                Ok(o) => self.items.push(Attached {
                    id: next_id(),
                    kind: FileKind::Other,
                    name: o.name,
                    media_type: o.media_type,
                    size: o.size,
                    accepted: false,
                    source: Some(o.source),
                    data: None,
                    thumb: None,
                    refusal: None,
                }),
            }
        }
    }

    /// The first thing that went wrong since the last gesture stays.
    pub fn say(&mut self, why: String) {
        self.notice.get_or_insert(why);
    }

    /// Takes the place of a standing notice.
    pub(crate) fn warn(&mut self, why: &str) {
        self.notice = Some(why.to_owned());
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// The question to ask now, if any: a file was added, or the vendor is not the one the verdicts are for. One
    /// question at a time; files already accepted come first. `None` while one is out.
    pub fn check_due(&mut self, vendor: VendorKind) -> Option<(u64, Vec<FileCandidate>)> {
        let new = self.items.iter().any(|i| !i.accepted);
        if self.check.is_some() || self.items.is_empty() || (!new && self.vendor == Some(vendor)) {
            return None;
        }
        let ordered = self.items.iter().filter(|i| i.accepted).chain(self.items.iter().filter(|i| !i.accepted));
        let (ids, files) =
            ordered.map(|i| (i.id, FileCandidate { name: i.name.clone(), media_type: i.media_type.clone(), size: i.size })).unzip();
        let ticket = next_id();
        self.check = Some(Check { ticket, vendor, ids });
        Some((ticket, files))
    }

    pub fn awaits(&self, ticket: u64) -> bool {
        self.check.as_ref().is_some_and(|c| c.ticket == ticket)
    }

    /// The host answered. A new file it refuses leaves with its words; an attached one it now refuses stays, marked.
    /// A failed question keeps what was accepted. Returns the files to read.
    pub fn checked(&mut self, ticket: u64, result: Result<Vec<FileVerdict>, ()>) -> Vec<ReadJob> {
        let Some(check) = self.check.take_if(|c| c.ticket == ticket) else { return Vec::new() };
        self.vendor = Some(check.vendor);
        let Ok(verdicts) = result else {
            let had_new = check.ids.iter().any(|id| self.items.iter().any(|i| i.id == *id && !i.accepted));
            self.items.retain(|i| i.accepted || !check.ids.contains(&i.id));
            self.say(if had_new { CHECK_FAILED } else { RECHECK_FAILED }.to_owned());
            return Vec::new();
        };
        let mut jobs = Vec::new();
        for (id, verdict) in check.ids.into_iter().zip(verdicts) {
            let Some(at) = self.items.iter().position(|i| i.id == id) else { continue };
            let item = &mut self.items[at];
            if !verdict.error.is_empty() {
                if item.accepted {
                    item.refusal = Some(verdict.error);
                } else {
                    self.items.remove(at);
                    self.say(verdict.error);
                }
                continue;
            }
            item.refusal = None;
            item.name = verdict.name;
            item.media_type = verdict.media_type;
            item.kind = verdict.kind;
            if !item.accepted {
                item.accepted = true;
                if let Some(source) = item.source.take() {
                    jobs.push(ReadJob {
                        id,
                        name: item.name.clone(),
                        media_type: item.media_type.clone(),
                        kind: item.kind,
                        size: item.size,
                        source,
                    });
                }
            }
        }
        jobs
    }

    /// A file was read, or could not be. A file removed meanwhile is forgotten.
    pub fn read(&mut self, id: u64, result: Result<ReadFile, String>) {
        let Some(at) = self.items.iter().position(|i| i.id == id) else { return };
        match result {
            Ok(file) => {
                self.items[at].data = Some(file.data);
                self.items[at].thumb = file.thumb;
            }
            Err(why) => {
                self.items.remove(at);
                self.say(why);
            }
        }
    }

    pub fn holds(&self, id: u64) -> bool {
        self.items.iter().any(|i| i.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.items.retain(|i| i.id != id);
        self.pastes.retain(|p| p.id != id);
        self.notice = None;
    }

    /// The files of a write, sharing their bytes. Only call with nothing blocking.
    pub fn uploads(&self) -> Vec<Upload> {
        self.items
            .iter()
            .filter_map(|i| i.data.clone().map(|data| Upload { name: i.name.clone(), media_type: i.media_type.clone(), data }))
            .collect()
    }

    /// The host took these: they leave. Files added since stay.
    pub fn sent(&mut self, ids: &[u64]) {
        self.items.retain(|i| !ids.contains(&i.id));
        self.pastes.retain(|p| !ids.contains(&p.id));
        if self.items.is_empty() {
            self.notice = None;
        }
    }

    /// Moves to another composer: only what is read can go, the rest would answer to the one left. What stays behind
    /// is said.
    pub fn settled(mut self) -> Self {
        let added = self.items.len();
        self.items.retain(|i| i.data.is_some());
        if self.preparing > 0 || self.items.len() < added {
            self.notice = Some(NOT_CARRIED.to_owned());
        }
        self.preparing = 0;
        self.check = None;
        self
    }

    /// What is left when the files are given up: the long pastes. They are the user's words, not files.
    pub(crate) fn without_files(&mut self) -> Self {
        Self { pastes: std::mem::take(&mut self.pastes), ..Self::default() }
    }

    /// `without_files`, with the words that say the files were given up.
    pub(crate) fn let_go(&mut self) -> Self {
        Self { notice: Some(LET_GO.to_owned()), ..self.without_files() }
    }

    /// Takes over `earlier`, handed on by another composer, ahead of what was added here. The host's limits are on
    /// the files together, so it is asked again about all of them.
    pub(crate) fn merge(&mut self, mut earlier: Tray) {
        if self.is_empty() {
            *self = earlier;
            return;
        }
        if let Some(why) = earlier.notice.take() {
            self.say(why);
        }
        earlier.pastes.append(&mut self.pastes);
        self.pastes = std::mem::take(&mut earlier.pastes);
        if earlier.items.is_empty() {
            return;
        }
        earlier.items.append(&mut self.items);
        if earlier.items.len() > MAX_CHECK_FILES {
            earlier.items.truncate(MAX_CHECK_FILES);
            self.say(TOO_MANY.to_owned());
        }
        self.items = earlier.items;
        self.check = None;
        self.vendor = None;
    }

    /// The link came back: no question asked before it will be answered.
    pub fn reconnected(&mut self) {
        if let Some(check) = self.check.take() {
            let had_new = self.items.iter().any(|i| !i.accepted && check.ids.contains(&i.id));
            if had_new {
                self.items.retain(|i| i.accepted || !check.ids.contains(&i.id));
                self.say(CHECK_FAILED.to_owned());
            }
        }
    }
}

#[cfg(test)]
#[path = "attach_model_tests.rs"]
pub(crate) mod tests;
