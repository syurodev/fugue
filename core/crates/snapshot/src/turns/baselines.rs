//! The content the files a turn changed had when it started, for the File | Diff view: bounded per
//! turn and per session, in memory only.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use fugue_workspace::files::{editable_text, FILE_READ_MAX_BYTES};
use zeroize::Zeroizing;

use crate::blobs::Blob;
use crate::diff::{Change, ChangeKind};

/// The largest file whose start-of-turn content is kept: the editor's own limit.
pub const BASELINE_FILE_CAP: u64 = FILE_READ_MAX_BYTES as u64;
pub(crate) const FILES_PER_TURN: usize = 16;
const SESSION_BYTES: usize = 4 << 20;
const SESSION_FILES: usize = 64;

/// What the host knows of the start of the turn that last changed a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaselineStatus {
    Available,
    TooLarge,
    None,
}

impl BaselineStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::TooLarge => "too_large",
            Self::None => "none",
        }
    }
}

/// The answer of `ReadTurnBaseline`. Its `Debug` shows no content.
#[derive(Clone, PartialEq, Eq)]
pub struct BaselineView {
    pub status: BaselineStatus,
    pub turn_id: String,
    pub content: String,
    pub file_existed: bool,
}

impl std::fmt::Debug for BaselineView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BaselineView").field("status", &self.status).field("file_existed", &self.file_existed).finish_non_exhaustive()
    }
}

/// One file's baseline.
pub(crate) struct Entry {
    pub(crate) turn: String,
    pub(crate) text: Zeroizing<String>,
    pub(crate) existed: bool,
    pub(crate) too_large: bool,
    /// Where the start of the turn stands among all turns started; set when it is stored.
    pub(crate) started: u64,
    /// A later turn of another session changed the file, or may have: no longer the latest start.
    pub(crate) overtaken: bool,
}

/// The files of a turn worth keeping, in the order of the diff: text files that were modified
/// (their content is read) or added (the baseline is empty).
pub(crate) fn candidates(changes: &[Change]) -> impl Iterator<Item = &Change> {
    changes.iter().filter(|c| !c.binary() && c.kind != ChangeKind::Deleted).take(FILES_PER_TURN)
}

/// The entry of a file the turn created: its baseline is empty.
pub(crate) fn added(turn: &str) -> Entry {
    Entry { turn: turn.to_owned(), text: Zeroizing::default(), existed: false, too_large: false, started: 0, overtaken: false }
}

/// The entry of a modified file from what the start tree holds; none for a file that is not text.
pub(crate) fn modified(turn: &str, blob: Option<&Blob>) -> Option<Entry> {
    let mut entry =
        Entry { turn: turn.to_owned(), text: Zeroizing::default(), existed: true, too_large: false, started: 0, overtaken: false };
    match blob? {
        Blob::TooLarge => entry.too_large = true,
        Blob::Missing => return None,
        Blob::Content(raw) => {
            let text = std::str::from_utf8(raw).ok().filter(|text| !text.contains('\0'))?;
            entry.text = Zeroizing::new(editable_text(text));
        }
    }
    Some(entry)
}

/// The entries of one turn's `kept` changes, in the order the Go host records them: the added
/// files, then the modified ones.
pub(crate) fn records(turn: &str, kept: &[&Change], blobs: &HashMap<Vec<u8>, Blob>) -> Vec<(Vec<u8>, Entry)> {
    let new = kept.iter().filter(|c| c.kind == ChangeKind::Added).map(|c| (c.path.clone(), added(turn)));
    let changed = kept.iter().filter(|c| c.kind == ChangeKind::Modified);
    new.chain(changed.filter_map(|c| modified(turn, blobs.get(&c.path)).map(|entry| (c.path.clone(), entry)))).collect()
}

#[derive(Default)]
struct Session {
    files: HashMap<PathBuf, Entry>,
    /// The keys of `files`, those of the oldest turn first.
    order: VecDeque<PathBuf>,
    bytes: usize,
}

/// The baselines of every session of the host.
#[derive(Default)]
pub(crate) struct Baselines(Mutex<HashMap<String, Session>>);

impl Baselines {
    /// Records what one turn started with; a file changed again replaces its older entry, and the
    /// oldest go when the session is over its bounds. An entry that `still` says no to is left out:
    /// it is asked under the lock, so that nothing comes back after [`Baselines::forget`].
    pub(crate) fn put(&self, session: &str, started: u64, entries: Vec<(PathBuf, Entry)>, still: impl Fn(&Path) -> bool) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let held = all.entry(session.to_owned()).or_default();
        for (path, mut entry) in entries.into_iter().filter(|(path, _)| still(path)) {
            entry.started = started;
            if let Some(old) = held.files.remove(&path) {
                held.bytes -= old.text.len();
                held.order.retain(|key| key != &path);
            }
            held.bytes += entry.text.len();
            held.order.push_back(path.clone());
            held.files.insert(path, entry);
        }
        while held.bytes > SESSION_BYTES || held.order.len() > SESSION_FILES {
            let Some(oldest) = held.order.pop_front() else { break };
            held.bytes -= held.files.remove(&oldest).map_or(0, |entry| entry.text.len());
        }
    }

    /// What a turn of the session that `started` at this place in the order means for what is kept:
    /// it changed the files `changed` and could not see into the directories `unseen`. An entry of
    /// an earlier turn of those is not the start of the last one, also when this turn keeps nothing
    /// of the file. The session's own are dropped; another session keeps its own, for a tab of it,
    /// but [`Baselines::holders`] no longer lists them.
    pub(crate) fn stale(&self, session: &str, started: u64, changed: &[PathBuf], unseen: &[PathBuf]) {
        let changed: std::collections::HashSet<&Path> = changed.iter().map(PathBuf::as_path).collect();
        let hit = |path: &Path| changed.contains(path) || unseen.iter().any(|dir| path.starts_with(dir));
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for (name, held) in all.iter_mut() {
            if name != session {
                for (path, entry) in &mut held.files {
                    entry.overtaken |= entry.started < started && hit(path);
                }
                continue;
            }
            held.files.retain(|path, entry| {
                let keep = !hit(path);
                held.bytes -= if keep { 0 } else { entry.text.len() };
                keep
            });
            held.order.retain(|path| !hit(path));
        }
    }

    /// The baseline of the file at `path`, canonical and absolute.
    pub(crate) fn view(&self, session: &str, path: &Path) -> BaselineView {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut view = BaselineView { status: BaselineStatus::None, turn_id: String::new(), content: String::new(), file_existed: false };
        let Some(entry) = all.get(session).and_then(|held| held.files.get(path)) else { return view };
        view.turn_id.clone_from(&entry.turn);
        if entry.too_large {
            (view.status, view.file_existed) = (BaselineStatus::TooLarge, true);
        } else {
            (view.status, view.file_existed) = (BaselineStatus::Available, entry.existed);
            view.content = entry.text.to_string();
        }
        view
    }

    /// The sessions whose baseline of the file is still of its latest change, the latest-started
    /// turn first.
    pub(crate) fn holders(&self, path: &Path) -> Vec<String> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let current = |held: &Session| held.files.get(path).filter(|entry| !entry.overtaken).map(|entry| entry.started);
        let mut held: Vec<(u64, &String)> = all.iter().filter_map(|(session, held)| Some((current(held)?, session))).collect();
        held.sort_unstable_by_key(|(started, _)| std::cmp::Reverse(*started));
        held.into_iter().map(|(_, session)| session.clone()).collect()
    }

    /// Drops what every session holds of the files at `paths`.
    pub(crate) fn forget(&self, paths: &[PathBuf]) {
        let gone: std::collections::HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        for held in self.0.lock().unwrap_or_else(PoisonError::into_inner).values_mut() {
            held.files.retain(|path, entry| {
                let keep = !gone.contains(path.as_path());
                held.bytes -= if keep { 0 } else { entry.text.len() };
                keep
            });
            held.order.retain(|path| !gone.contains(path.as_path()));
        }
    }

    pub(crate) fn drop_session(&self, session: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(session);
    }
}
