//! What the Code slot of one window reads and watches (FUG-496): only the tab in view has its content, nothing is read
//! while the slot is closed, and a watched file is read again when the host says it changed. Nothing is polled.
//!
//! Purpose: the rules, with no GPUI and no link: each step answers the commands to send.
//! Owner: the store layer. Callers: the Code module.

use std::collections::HashMap;

use fugue_hostlink::{CodeCommand, CodeUpdate, FileAt, FileBody, FileRead};

use crate::code_tabs::CodeState;

/// Reads and watches of one window.
pub struct CodeReads {
    window_id: String,
    /// The tab in view while the slot is open.
    want: Option<FileAt>,
    /// The content of that tab, once read.
    shown: Option<FileRead>,
    /// The code of the failure of its last read.
    failed: Option<String>,
    /// The number of the newest answer taken.
    seq: u64,
    /// The tabs of the workspace shown while the slot is open.
    tabs: Vec<FileAt>,
    /// Where a tab's file is below a root, learned from its reads: what the host can watch.
    named: HashMap<FileAt, FileAt>,
    watched: Vec<FileAt>,
}

/// True for a path relative to a root, which the host can watch as it is.
fn is_relative(path: &str) -> bool {
    !path.starts_with('/') && path != "~" && !path.starts_with("~/")
}

impl CodeReads {
    pub fn new(window_id: &str) -> Self {
        Self {
            window_id: window_id.to_owned(),
            want: None,
            shown: None,
            failed: None,
            seq: 0,
            tabs: Vec::new(),
            named: HashMap::new(),
            watched: Vec::new(),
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
        let workspace = code.shown().filter(|_| open);
        let at = |root: &str, path: &str| {
            workspace.map(|id| FileAt { workspace_id: id.to_owned(), root: root.to_owned(), path: path.to_owned() })
        };
        self.tabs = code.tabs().filter_map(|tab| at(&tab.root, &tab.path)).collect();
        let want = code.active().and_then(|(_, tab)| at(&tab.root, &tab.path));
        let mut commands = Vec::new();
        if want != self.want {
            (self.want, self.shown, self.failed) = (want, None, None);
            commands.extend(self.reread());
        }
        self.named.retain(|tab, _| self.tabs.contains(tab));
        commands.extend(self.watch());
        commands
    }

    /// Reads the tab in view again: unchanged, the host does not send it. For a window that comes into focus.
    pub fn reread(&self) -> Option<CodeCommand> {
        let at = self.want.clone()?;
        let stamp = self.shown.as_ref().map(|read| read.stamp.clone()).unwrap_or_default();
        Some(CodeCommand::Read { at, stamp })
    }

    pub fn apply(&mut self, update: &CodeUpdate) -> Vec<CodeCommand> {
        match update {
            CodeUpdate::Read { seq, at, result } => {
                // An answer for a tab no longer in view, or older than one taken, says nothing now.
                if self.want.as_ref() != Some(at) || *seq < self.seq {
                    return Vec::new();
                }
                self.seq = *seq;
                match result {
                    Ok(read) => self.take(at.clone(), read.as_ref().clone()),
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
            CodeUpdate::Changed { at, .. } => {
                let ours = self.want.as_ref().is_some_and(|want| self.named.get(want).unwrap_or(want) == at);
                self.reread().filter(|_| ours).into_iter().collect()
            }
            CodeUpdate::Resync => {
                // The host of a new connection holds no set of this window.
                self.watched.clear();
                self.reread().into_iter().chain(self.watch()).collect()
            }
            CodeUpdate::Followed { .. } => Vec::new(),
        }
    }

    fn take(&mut self, at: FileAt, read: FileRead) {
        self.failed = None;
        if !read.root_name.is_empty() {
            let name = FileAt { root: read.root_name.clone(), path: read.root_relative_path.clone(), ..at.clone() };
            self.named.insert(at, name);
        }
        if read.body != FileBody::Unchanged {
            self.shown = Some(read);
        }
    }

    /// The command that brings the host's set to what it should be, when it is not that.
    fn watch(&mut self) -> Option<CodeCommand> {
        let mut files: Vec<FileAt> = Vec::new();
        for tab in &self.tabs {
            let name = self.named.get(tab).or_else(|| Some(tab).filter(|tab| is_relative(&tab.path)));
            if let Some(name) = name.filter(|name| !files.contains(name)) {
                files.push(name.clone());
            }
        }
        if files == self.watched {
            return None;
        }
        self.watched.clone_from(&files);
        Some(CodeCommand::Watch { window_id: self.window_id.clone(), files })
    }
}

#[cfg(test)]
#[path = "code_reads_tests.rs"]
mod tests;
