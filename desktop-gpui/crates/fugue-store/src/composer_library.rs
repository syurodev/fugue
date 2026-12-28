//! What the composers of the app share and keep (FUG-581): the drafts of sessions and the user's prompt templates. One
//! entity per app. It is written through a `LibraryStorage` the app gives it, off the UI thread, after the typing pauses,
//! and at quit. With no storage (the demo, tests) it lives in memory only. Nothing runs while nothing changes.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_hostlink::{ComposerUpdate, Write};
use gpui::{App, AppContext as _, Context, Entity, Global, Task, WindowId};

use crate::draft_book::DraftBook;
use crate::dropped_paths::{LateFiles, LatePaths};
use crate::prompt_templates::{
    builtin_templates, custom_template, encode_templates, parse_templates, PromptTemplate, MAX_CUSTOM_TEMPLATES,
};

/// How long after a change the file is written.
const WRITE_AFTER: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryFile {
    Drafts,
    Templates,
}

impl LibraryFile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Drafts => "composer-drafts.json",
            Self::Templates => "prompt-templates.json",
        }
    }

    /// A file larger than this is not read: it is above what the limits allow, whatever the characters.
    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Drafts => 8 * 1024 * 1024,
            Self::Templates => 4 * 1024 * 1024,
        }
    }

    fn at(self) -> usize {
        self as usize
    }
}

/// Where the library's files are kept: private files of the user's, replaced whole.
pub trait LibraryStorage: Send + Sync + 'static {
    /// `None` when there is no file, or it is not a private file within its size.
    fn read(&self, file: LibraryFile) -> Option<Vec<u8>>;
    fn write(&self, file: LibraryFile, bytes: &[u8]);
}

/// The newest revision written of each file, held while writing: a slow older write cannot replace a newer one.
type Written = Arc<Mutex<[u64; 2]>>;

#[derive(Default)]
pub struct ComposerLibrary {
    drafts: DraftBook,
    late: LateFiles,
    custom: Vec<PromptTemplate>,
    storage: Option<Arc<dyn LibraryStorage>>,
    /// The revision of each file's content, and whether it changed since it was last handed to a write.
    revision: [u64; 2],
    dirty: [bool; 2],
    written: Written,
    timer: Option<Task<()>>,
}

struct Shared(Entity<ComposerLibrary>);

/// The draft that `update` ends: a session that closed, or a draft that became a session.
pub(crate) fn gone_draft(update: &ComposerUpdate) -> Option<String> {
    match update {
        ComposerUpdate::Written { op: Write::Close, session_id, result: Ok(()) } => Some(session_id.clone()),
        ComposerUpdate::Started { workspace_id, result: Ok(_), .. } => Some(format!("draft:{workspace_id}")),
        _ => None,
    }
}

/// Drops the files waiting for these drafts: they were sent, or their session is gone.
pub(crate) fn forget_late(keys: Vec<String>, cx: &mut App) {
    if keys.is_empty() {
        return;
    }
    ComposerLibrary::global(cx).update(cx, |library, _| keys.iter().for_each(|key| library.forget_late_paths(key)));
}

impl Global for Shared {}

struct Job {
    file: LibraryFile,
    revision: u64,
    bytes: Vec<u8>,
}

fn write(storage: &dyn LibraryStorage, written: &Written, job: Job) {
    let mut last = written.lock().unwrap_or_else(PoisonError::into_inner);
    if job.revision > last[job.file.at()] {
        storage.write(job.file, &job.bytes);
        last[job.file.at()] = job.revision;
    }
}

impl ComposerLibrary {
    /// Reads what `storage` holds and makes it the app's library. Call once, at start.
    pub fn install(storage: Arc<dyn LibraryStorage>, cx: &mut App) {
        let drafts = storage.read(LibraryFile::Drafts).map_or_else(DraftBook::default, |b| DraftBook::parse(&b));
        let custom = storage.read(LibraryFile::Templates).map_or_else(Vec::new, |b| parse_templates(&b));
        let library = cx.new(|_| Self { drafts, custom, storage: Some(storage), ..Self::default() });
        cx.on_app_quit({
            let library = library.clone();
            move |cx| {
                library.update(cx, |library, _| library.flush());
                async {}
            }
        })
        .detach();
        cx.set_global(Shared(library));
    }

    /// The app's library; one in memory when none was installed.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let library = cx.new(|_| Self::default());
        cx.set_global(Shared(library.clone()));
        library
    }

    pub(crate) fn draft(&self, key: &str) -> Option<&str> {
        self.drafts.get(key)
    }

    pub(crate) fn set_draft(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        if self.drafts.set(key, text) {
            self.changed(LibraryFile::Drafts, cx);
        }
    }

    pub(crate) fn draft_sent(&mut self, key: &str, sent: &str, cx: &mut Context<Self>) {
        if self.drafts.sent(key, sent) {
            self.changed(LibraryFile::Drafts, cx);
        }
    }

    /// Keeps files chosen in `window` for the draft `key` until a view shows it, and tells the views.
    pub fn hold_late_paths(&mut self, key: &str, window: WindowId, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.late.hold(key, window, paths);
        cx.notify();
    }

    /// `open` are the windows there are now.
    pub fn take_late_paths(&mut self, key: &str, window: WindowId, open: &[WindowId]) -> Option<LatePaths> {
        self.late.take(key, window, open)
    }

    pub(crate) fn forget_late_paths(&mut self, key: &str) {
        self.late.forget(key);
    }

    /// The vault locked.
    pub(crate) fn clear_late_paths(&mut self) {
        self.late.clear();
    }

    /// The user's templates, newest first, then the built-in ones.
    pub fn templates(&self) -> Vec<PromptTemplate> {
        self.custom.iter().cloned().chain(builtin_templates()).collect()
    }

    /// True when the template was saved: it needs words, and there is room for it.
    pub fn save_template(&mut self, title: &str, body: &str, cx: &mut Context<Self>) -> bool {
        let Some(template) = custom_template(&uuid::Uuid::new_v4().to_string(), title, body) else { return false };
        self.custom.insert(0, template);
        self.custom.truncate(MAX_CUSTOM_TEMPLATES);
        self.changed(LibraryFile::Templates, cx);
        cx.notify();
        true
    }

    pub fn delete_template(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.custom.len();
        self.custom.retain(|t| t.id != id);
        if self.custom.len() != before {
            self.changed(LibraryFile::Templates, cx);
            cx.notify();
        }
    }

    fn changed(&mut self, file: LibraryFile, cx: &mut Context<Self>) {
        self.revision[file.at()] += 1;
        if self.storage.is_none() {
            return;
        }
        self.dirty[file.at()] = true;
        if self.timer.is_none() {
            self.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WRITE_AFTER).await;
                this.update(cx, |library, cx| {
                    library.timer = None;
                    let Some(storage) = library.storage.clone() else { return };
                    let (jobs, written) = (library.take_jobs(), library.written.clone());
                    cx.background_spawn(async move { jobs.into_iter().for_each(|job| write(&*storage, &written, job)) }).detach();
                })
                .ok();
            }));
        }
    }

    fn take_jobs(&mut self) -> Vec<Job> {
        let mut jobs = Vec::new();
        for file in [LibraryFile::Drafts, LibraryFile::Templates] {
            if std::mem::take(&mut self.dirty[file.at()]) {
                let bytes = match file {
                    LibraryFile::Drafts => self.drafts.encode(),
                    LibraryFile::Templates => encode_templates(&self.custom),
                };
                jobs.push(Job { file, revision: self.revision[file.at()], bytes });
            }
        }
        jobs
    }

    /// Writes what is not written yet, now and on this thread: the app is quitting.
    fn flush(&mut self) {
        self.timer = None;
        let Some(storage) = self.storage.clone() else { return };
        for file in [LibraryFile::Drafts, LibraryFile::Templates] {
            // A write handed to the background may not have run: the newest content is written here whatever it did.
            self.dirty[file.at()] = self.revision[file.at()] > 0;
        }
        for job in self.take_jobs() {
            write(&*storage, &self.written, job);
        }
    }
}

#[cfg(test)]
#[path = "composer_library_tests.rs"]
mod tests;
