//! Attachments of the composer (FUG-580). They belong to the draft key, like the typed text, so switching sessions or
//! panes keeps them with their own session and every view of a composer shows the same ones. The rules of one tray
//! are in `attach_model.rs`, the reading in `attach_read.rs`.

use fugue_hostlink::{ComposerCommand, FileVerdict, RpcFailure, VendorKind, MAX_CHECK_FILES};
use gpui::{AppContext as _, Context, PathPromptOptions, Task};

use crate::attach_model::{Attached, Offered, ReadJob, Tray, TOO_MANY};
use crate::attach_read::{inspect, read, Picked};
use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Effect, Target};
use crate::dropped_paths::{sort, Sorted};

const DIALOG_FAILED: &str = "The file dialog could not be opened.";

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

    /// A gesture's files are open. Nothing when the tray `prepare` made is gone: its session closed, or it moved on.
    pub(crate) fn offer(&mut self, key: &str, files: Vec<Result<Offered, String>>, over: bool) {
        let Some(tray) = self.files.get_mut(key).filter(|t| t.pending()) else { return };
        tray.offered(files);
        if over {
            tray.say(TOO_MANY.to_owned());
        }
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
    /// Files the user dropped or pasted, for the target shown at that moment. Returns what goes into its prompt.
    pub fn add_files(&mut self, picked: Vec<Picked>, cx: &mut Context<Self>) -> Option<String> {
        let key = self.state.key()?;
        self.add_files_to(key, picked, cx)
    }

    /// Images and PDFs become files of the draft `key`; the paths of the rest are returned for its prompt.
    pub fn add_files_to(&mut self, key: String, picked: Vec<Picked>, cx: &mut Context<Self>) -> Option<String> {
        if picked.is_empty() {
            return None;
        }
        let Sorted { mut chips, paths, refused } = sort(picked);
        let over = chips.len() > MAX_CHECK_FILES;
        chips.truncate(MAX_CHECK_FILES);
        let tray = self.state.tray_mut(&key);
        if chips.is_empty() {
            tray.dismiss_notice();
        } else {
            tray.prepare();
        }
        if let Some(why) = refused {
            tray.say(why);
        }
        self.state.prune_files();
        cx.notify();
        if !chips.is_empty() {
            self.open_files(key, chips, over, cx);
        }
        paths
    }

    fn open_files(&mut self, key: String, picked: Vec<Picked>, over: bool, cx: &mut Context<Self>) {
        let opening = cx.background_spawn(async move { picked.into_iter().map(inspect).collect::<Vec<_>>() });
        cx.spawn(async move |this, cx| {
            let files = opening.await;
            this.update(cx, |store, cx| {
                store.state.offer(&key, files, over);
                store.check_files(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens the platform's file dialog. The choice comes back with the draft it was asked for.
    pub fn pick_files(&mut self, cx: &mut Context<Self>) -> Task<Option<(String, Vec<Picked>)>> {
        let Some(key) = self.state.key() else { return Task::ready(None) };
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| match chosen.await {
            Ok(Ok(Some(paths))) => Some((key, paths.into_iter().map(Picked::Path).collect())),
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
