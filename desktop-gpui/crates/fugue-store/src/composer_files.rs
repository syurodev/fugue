//! Attachments of the composer (FUG-580). They belong to the draft key, like the typed text, so switching sessions or
//! panes keeps them with their own session and every view of a composer shows the same ones. The rules of one tray
//! are in `attach_model.rs`, the reading in `attach_read.rs`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fugue_hostlink::{ComposerCommand, FileVerdict, RpcFailure, VendorKind};
use gpui::{AppContext as _, Context, FutureExt as _, Global, PathPromptOptions, Task};

use crate::attach_model::{Attached, Offered, ReadJob, Tray, TOO_MANY};
use crate::attach_read::{read, Picked};
use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Effect, Target};
use crate::dropped_paths::{look, Looked, Named};

const DIALOG_FAILED: &str = "The file dialog could not be opened.";
pub(crate) const NOT_LOOKED: &str = "The files could not be looked at, so they were not added. Check that their drive answers.";
pub(crate) const STILL_WAITING: &str = "Earlier files are still waiting on a drive that does not answer. Check the drive or restart Fugue.";
/// How long a gesture's files may take to be looked at: a dead network mount never answers.
pub(crate) const LOOK_DEADLINE: Duration = Duration::from_secs(10);
/// The lookups that can be out at once. A hung one keeps a thread of the background pool until the system gives up,
/// whatever the deadline, so no more than this many are ever held.
const MAX_LOOKING: usize = 2;

/// Counts the lookups that are out: each holds a clone.
#[derive(Default)]
struct Looking(Arc<()>);
impl Global for Looking {}

/// What a gesture leaves for the view that made it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    /// The paths for the prompt.
    pub named: Option<Named>,
    /// Images and PDFs whose draft has no tray to take them any more.
    pub lost: usize,
}

impl ComposerState {
    /// The tray of the shown target.
    pub fn tray(&self) -> Option<&Tray> {
        self.files.get(&self.key()?)
    }

    /// The files of the shown target.
    pub fn attached(&self) -> &[Attached] {
        self.tray().map_or(&[], Tray::items)
    }

    /// Why nothing can be sent now because of a file.
    pub fn files_block(&self) -> Option<String> {
        self.tray().and_then(Tray::block)
    }

    fn vendor_now(&self) -> Option<VendorKind> {
        let vendor = match self.target() {
            Target::None => None,
            Target::Draft(_) => self.draft().and_then(|d| d.choice.vendor),
            Target::Session(_) => self.info().and_then(|i| i.vendor),
        };
        vendor.filter(|v| *v != VendorKind::Other)
    }

    /// The question about the shown target's files that is due now. Nothing until the vendor is known.
    pub(crate) fn check_due(&mut self) -> Option<ComposerCommand> {
        let (key, vendor) = (self.key()?, self.vendor_now()?);
        let (ticket, files) = self.files.get_mut(&key)?.check_due(vendor)?;
        let session_id = match self.target() {
            Target::Session(id) => Some(id.clone()),
            _ => None,
        };
        Some(ComposerCommand::CheckFiles { ticket, session_id, requester: 0, vendor, files })
    }

    /// The host answered a question: the files to read now.
    pub(crate) fn on_checked(&mut self, ticket: u64, result: Result<Vec<FileVerdict>, RpcFailure>) -> Vec<ReadJob> {
        let Some(tray) = self.files.values_mut().find(|t| t.awaits(ticket)) else { return Vec::new() };
        tray.checked(ticket, result.map_err(drop))
    }

    /// A gesture's files are open, with the first path it left out. False when the tray `prepare` made is gone: its
    /// session closed, or it moved on.
    pub(crate) fn offer(&mut self, key: &str, files: Vec<Result<Offered, String>>, over: bool, refused: Option<String>) -> bool {
        let Some(tray) = self.files.get_mut(key).filter(|t| t.pending()) else { return false };
        if let Some(why) = refused {
            tray.say(why);
        }
        tray.offered(files);
        if over {
            tray.say(TOO_MANY.to_owned());
        }
        true
    }

    /// The tray under `key`, wherever the file went.
    pub(crate) fn tray_mut(&mut self, key: &str) -> &mut Tray {
        self.files.entry(key.to_owned()).or_default()
    }

    pub(crate) fn tray_of(&mut self, id: u64) -> Option<&mut Tray> {
        self.files.values_mut().find(|t| t.holds(id))
    }

    /// A session that is gone, closed or removed, keeps no files. Its long pastes stay: a closed or archived session
    /// comes back, and they are words the user put in.
    pub(crate) fn drop_files(&mut self, key: &str) {
        if let Some(tray) = self.files.get_mut(key) {
            *tray = tray.without_files();
        }
        self.prune_files();
    }

    /// Forgets trays with nothing in them.
    pub(crate) fn prune_files(&mut self) {
        self.files.retain(|_, tray| !tray.is_empty());
    }
}

impl ComposerStore {
    /// Files the user added to the draft `key`: images and PDFs become its files, and the paths of the rest are
    /// returned for its prompt. Nothing can be sent while they are looked at, for `LOOK_DEADLINE` at most.
    pub fn add_files_to(&mut self, key: String, picked: Vec<Picked>, cx: &mut Context<Self>) -> Task<Added> {
        if picked.is_empty() {
            return Task::ready(Added::default());
        }
        // Bytes off the clipboard touch no file system: nothing of theirs can hang.
        let by_path = picked.iter().any(|p| matches!(p, Picked::Path(_)));
        self.add_looked(key, by_path, async move { look(picked) }, cx)
    }

    /// `add_files_to` with the look given; `by_path` when it goes to the file system.
    pub(crate) fn add_looked(
        &mut self,
        key: String,
        by_path: bool,
        looking: impl Future<Output = Looked> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Added> {
        let out = &cx.default_global::<Looking>().0;
        let slot = (by_path && Arc::strong_count(out) <= MAX_LOOKING).then(|| out.clone());
        if by_path && slot.is_none() {
            self.state.tray_mut(&key).warn(STILL_WAITING);
            cx.notify();
            return Task::ready(Added::default());
        }
        self.state.tray_mut(&key).prepare();
        cx.notify();
        // The slot is let go when the look ends, not when nobody waits for it any more.
        let mut looking = cx.background_spawn(async move {
            let _slot = slot;
            looking.await
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let looked = (&mut looking).with_timeout(LOOK_DEADLINE, &executor).await;
            let given_up = looked.is_err();
            if given_up {
                // Not cancelled: a blocked call cannot be, and the look keeps its slot until it returns.
                looking.detach();
            }
            let Looked { files, over, named, refused } = looked.unwrap_or_default();
            let chips = files.len();
            let kept = this.update(cx, |store, cx| {
                let kept = store.state.offer(&key, files, over, refused);
                if given_up && kept {
                    store.state.tray_mut(&key).warn(NOT_LOOKED);
                }
                store.state.prune_files();
                store.check_files(cx);
                cx.notify();
                kept
            });
            Added { named, lost: if kept.unwrap_or(false) { 0 } else { chips } }
        })
    }

    /// Opens the platform's file dialog. The choice comes back with the draft it was asked for.
    pub fn pick_files(&mut self, cx: &mut Context<Self>) -> Task<Option<(String, Vec<PathBuf>)>> {
        let Some(key) = self.state.key() else { return Task::ready(None) };
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| match chosen.await {
            Ok(Ok(Some(paths))) => Some((key, paths)),
            Ok(Ok(None)) => None,
            _ => {
                this.update(cx, |store, cx| {
                    store.state.tray_mut(&key).say(DIALOG_FAILED.to_owned());
                    cx.notify();
                })
                .ok();
                None
            }
        })
    }

    /// Asks the host about the shown target's files when a question is due.
    pub(crate) fn check_files(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.state.check_due() {
            self.send(command, cx);
        }
    }

    pub(crate) fn files_checked(&mut self, ticket: u64, result: Result<Vec<FileVerdict>, RpcFailure>, cx: &mut Context<Self>) -> Effect {
        let jobs = self.state.on_checked(ticket, result);
        self.read_files(jobs, cx);
        Effect::default()
    }

    /// Reads accepted files one after another, so ten large ones are not all in memory twice.
    pub(crate) fn read_files(&mut self, jobs: Vec<ReadJob>, cx: &mut Context<Self>) {
        if jobs.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            for job in jobs {
                let id = job.id;
                let result = cx.background_spawn(async move { read(job) }).await;
                let alive = this.update(cx, |store, cx| {
                    if let Some(tray) = store.state.tray_of(id) {
                        tray.read(id, result);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn remove_file(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tray) = self.state.tray_of(id) {
            tray.remove(id);
        }
        self.state.prune_files();
        self.check_files(cx);
        cx.notify();
    }

    pub fn dismiss_files_notice(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.state.key() {
            self.state.tray_mut(&key).dismiss_notice();
        }
        self.state.prune_files();
        cx.notify();
    }

    /// The host no longer lists this session: its files go.
    pub fn drop_files(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.state.drop_files(session_id);
        cx.notify();
    }
}
