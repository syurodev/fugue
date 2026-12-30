//! What the Code slot of one window reads and watches (FUG-496): only the tab in view has its content, nothing is read
//! while the slot is closed, and a watched file is read again when the host says it changed. Nothing is polled.
//!
//! Purpose: the rules, with no GPUI and no link: each step answers the commands to send.
//! Owner: the store layer. Callers: the Code module.

use fugue_hostlink::{CodeCommand, CodeUpdate, FileAt, FileBody, FileRead};

use crate::code_tabs::CodeState;
use crate::requester::next_token;

/// Reads and watches of one window.
pub struct CodeReads {
    /// This window's token: the answers of another's calls are not taken.
    owner: u64,
    window_id: String,
    /// The tab in view while the slot is open.
    want: Option<FileAt>,
    /// The content of that tab, once read.
    shown: Option<FileRead>,
    /// The code of the failure of its last read.
    failed: Option<String>,
    /// The number of the newest answer taken.
    seq: u64,
    /// The set on its way to the host, one at a time.
    sending: Option<Vec<FileAt>>,
    /// The set the host holds for this window; `None` when that is not known.
    held: Option<Vec<FileAt>>,
    /// A tab a read has given another name, for the grid to take.
    named: Option<Renamed>,
    locked: bool,
}

/// The tab `from` is the file `to`: by its root and the path below it, or by its real path outside every root.
#[derive(Clone, PartialEq, Eq)]
pub struct Renamed {
    pub from: FileAt,
    pub to: FileAt,
}

impl CodeReads {
    pub fn new(window_id: &str) -> Self {
        Self {
            owner: next_token(),
            window_id: window_id.to_owned(),
            want: None,
            shown: None,
            failed: None,
            seq: 0,
            sending: None,
            held: Some(Vec::new()),
            named: None,
            locked: false,
        }
    }

    pub fn shown(&self) -> Option<&FileRead> {
        self.shown.as_ref()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Takes in what the slot shows now: `open` when there is a Code slot, and the tabs.
    pub fn sync(&mut self, open: bool, code: &CodeState) -> Vec<CodeCommand> {
        let workspace = code.shown().filter(|_| open && !self.locked);
        let want = workspace.zip(code.active()).map(|(workspace, (_, tab))| FileAt {
            workspace_id: workspace.to_owned(),
            root: tab.root.clone(),
            path: tab.path.clone(),
        });
        let mut commands = Vec::new();
        if want != self.want {
            (self.want, self.shown, self.failed) = (want, None, None);
            commands.extend(self.reread());
        }
        commands.extend(self.watch());
        commands
    }

    /// A locked vault releases the content and the watched files, and nothing is read until it opens and the slot
    /// syncs again.
    pub fn set_locked(&mut self, locked: bool) -> Vec<CodeCommand> {
        if std::mem::replace(&mut self.locked, locked) == locked || !locked {
            return Vec::new();
        }
        (self.want, self.shown, self.failed, self.named) = (None, None, None, None);
        self.watch().into_iter().collect()
    }

    /// Reads the tab in view again: unchanged, the host does not send it. For a window that comes into focus, which is
    /// also how a file outside every root, that cannot be watched, is seen to have changed.
    pub fn reread(&self) -> Option<CodeCommand> {
        let at = self.want.clone()?;
        let stamp = self.shown.as_ref().map(|read| read.stamp.clone()).unwrap_or_default();
        Some(CodeCommand::Read { owner: self.owner, at, stamp })
    }

    /// Asks where a link written in the tab in view leads.
    pub fn follow(&self, destination: &str) -> Option<CodeCommand> {
        let at = self.want.clone()?;
        Some(CodeCommand::Follow { owner: self.owner, at, destination: destination.to_owned() })
    }

    /// True for an answer to a link this window asked about.
    pub fn owns(&self, update: &CodeUpdate) -> bool {
        matches!(update, CodeUpdate::Followed { owner, .. } if *owner == self.owner)
    }

    /// The new name of a tab, to give to `CodeState::name` before the next sync.
    pub fn take_named(&mut self) -> Option<Renamed> {
        self.named.take()
    }

    pub fn apply(&mut self, update: &CodeUpdate) -> Vec<CodeCommand> {
        match update {
            CodeUpdate::Read { owner, seq, at, result } => {
                // An answer of another window, for a tab no longer in view, or older than one taken, says nothing.
                if *owner != self.owner || self.want.as_ref() != Some(at) || *seq < self.seq {
                    return Vec::new();
                }
                self.seq = *seq;
                match result {
                    Ok(read) => self.take(at, read),
                    Err(failure) => {
                        // What is shown stays through a lost connection.
                        if failure.code != "unavailable" {
                            self.shown = None;
                        }
                        self.failed = Some(failure.code.clone());
                    }
                }
                self.watch().into_iter().collect()
            }
            CodeUpdate::Watched { owner, files, result } => {
                if *owner != self.owner || self.sending.as_ref() != Some(files) {
                    return Vec::new();
                }
                self.sending = None;
                if result.is_err() {
                    // What the host holds is not known. A newer set goes now; the same one waits for the next read
                    // or a new connection, so a refused set is not sent in a loop.
                    self.held = None;
                    return if self.wanted() == *files { Vec::new() } else { self.watch().into_iter().collect() };
                }
                self.held = Some(files.clone());
                // A write between the read and the registration would never be told: read once more.
                let again = !files.is_empty() && self.wanted() == *files;
                let again = self.reread().filter(|_| again);
                again.into_iter().chain(self.watch()).collect()
            }
            CodeUpdate::Changed { at, .. } => {
                let ours = self.wanted().contains(at);
                self.reread().filter(|_| ours).into_iter().collect()
            }
            CodeUpdate::Resync => {
                // The host of a new connection holds no set of this window.
                (self.sending, self.held) = (None, Some(Vec::new()));
                self.reread().into_iter().chain(self.watch()).collect()
            }
            CodeUpdate::Followed { .. } => Vec::new(),
        }
    }

    fn take(&mut self, at: &FileAt, read: &FileRead) {
        self.failed = None;
        if read.body != FileBody::Unchanged {
            self.shown = Some(read.clone());
        }
        let (root, path) = match read.root_name.as_str() {
            "" => (String::new(), read.resolved_path.clone()),
            root => (root.to_owned(), read.root_relative_path.clone()),
        };
        let to = FileAt { root, path, ..at.clone() };
        if !to.path.is_empty() && to != *at {
            self.want = Some(to.clone());
            self.named = Some(Renamed { from: at.clone(), to });
        }
    }

    /// The files to hear of: the one in view, once a read has named its root. A file outside every root cannot be
    /// watched, and a tab not in view is read again when it comes into view.
    fn wanted(&self) -> Vec<FileAt> {
        let named = self.shown.as_ref().filter(|read| !read.root_name.is_empty());
        let file = named.zip(self.want.as_ref()).map(|(read, want)| FileAt {
            root: read.root_name.clone(),
            path: read.root_relative_path.clone(),
            ..want.clone()
        });
        file.into_iter().collect()
    }

    /// The command that brings the host's set to what it should be, when it is not that and none is on its way.
    fn watch(&mut self) -> Option<CodeCommand> {
        let files = self.wanted();
        if self.sending.is_some() || self.held.as_ref() == Some(&files) {
            return None;
        }
        self.sending = Some(files.clone());
        Some(CodeCommand::Watch { owner: self.owner, window_id: self.window_id.clone(), files })
    }
}

#[cfg(test)]
#[path = "code_reads_tests.rs"]
mod tests;
