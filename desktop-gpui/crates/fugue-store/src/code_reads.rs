//! What the Code slot of one window reads and watches (FUG-496): only the tab in view has its content, nothing is read
//! while the slot is closed, and a watched file is read again when the host says it changed. Nothing is polled.
//!
//! Purpose: the rules, with no GPUI and no link: each step answers the commands to send.
//! Owner: the store layer. Callers: the Code module.

use std::collections::BTreeSet;

#[cfg(any(test, feature = "test-support"))]
use fugue_hostlink::RpcFailure;
use fugue_hostlink::{CodeCommand, CodeUpdate, FileAt, FileBody, FileRead, LineMarks, MarksAsk};

use crate::code_marks::FileMarks;
use crate::code_tabs::{is_name, CodeState};
use crate::requester::next_token;

/// Reads and watches of one window.
pub struct CodeReads {
    /// This window's token: the answers of another's calls are not taken.
    owner: u64,
    /// The token of the links and checks asked while one file is in view: what was asked before the slot closed,
    /// locked or showed another file is not taken.
    asker: u64,
    window_id: String,
    /// The tab in view while the slot is open.
    want: Option<FileAt>,
    /// The content of that tab, once read.
    shown: Option<FileRead>,
    /// The changed lines of that content.
    marks: Option<FileMarks>,
    /// What the reads of it ask beside the file.
    ask: MarksAsk,
    /// The old texts asked for again since they were opened: once each, so that one the host never gives whole
    /// is not asked for without end.
    asked_again: BTreeSet<u32>,
    /// The code of the failure of its last read.
    failed: Option<String>,
    /// The number of the newest answer taken.
    seq: u64,
    /// The set on its way to the host, one at a time.
    sending: Option<Vec<FileAt>>,
    /// The set the host holds for this window; `None` when that is not known.
    held: Option<Vec<FileAt>>,
    /// A set the host did not take: not sent again until a read is answered or the connection is new.
    refused: Option<Vec<FileAt>>,
    /// The connection was renewed while a set was on its way: its answer says nothing of what the host holds.
    stale: bool,
    /// A workspace a read says does not exist, for the grid to forget.
    gone: Option<String>,
    /// A tab a read has given another name, for the grid to take.
    named: Option<Renamed>,
    locked: bool,
}

/// The tab `from` is the file `to`: by its root and the path below it, or by its real path outside every root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    pub from: FileAt,
    pub to: FileAt,
    /// The old path is only another way of writing the file, not a link to it.
    pub spelled: bool,
}

impl CodeReads {
    pub fn new(window_id: &str) -> Self {
        Self {
            owner: next_token(),
            asker: next_token(),
            window_id: window_id.to_owned(),
            want: None,
            shown: None,
            marks: None,
            ask: MarksAsk::default(),
            asked_again: BTreeSet::new(),
            failed: None,
            seq: 0,
            sending: None,
            held: Some(Vec::new()),
            refused: None,
            stale: false,
            gone: None,
            named: None,
            locked: false,
        }
    }

    pub fn shown(&self) -> Option<&FileRead> {
        self.shown.as_ref()
    }

    pub fn marks(&self) -> Option<&FileMarks> {
        self.marks.as_ref()
    }

    /// Shows the old lines of a change of the file in view, or hides them again.
    pub fn toggle_old(&mut self, old_start_line: u32) -> bool {
        match &mut self.marks {
            Some(FileMarks::Ready(lines)) => lines.toggle(old_start_line),
            _ => false,
        }
    }

    /// Asks for the whole old text of a change that was cut. Later reads keep asking for it, so that
    /// it is not cut again.
    pub fn show_all(&mut self, old_start_line: u32) -> Option<CodeCommand> {
        self.ask.full_old_line = old_start_line;
        self.asked_again.remove(&old_start_line);
        self.reread()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// An answer to this window's read of the file in view, as the link would report it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer(&self, result: Result<FileRead, RpcFailure>) -> Option<CodeUpdate> {
        let at = self.want.clone()?;
        let session = self.ask.session_id.clone();
        Some(CodeUpdate::Read { owner: self.owner, seq: self.seq + 1, at, session, result: result.map(Box::new), marks: None })
    }

    /// The same, with marks that hold one removed line.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer_marked(&self, read: FileRead) -> Option<CodeUpdate> {
        self.answer_changed(read, &[(1, "removed", false)], &[])
    }

    /// The same as `answer_changed`, counted from the start of turn `turn`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer_of_turn(&self, read: FileRead, turn: &str, gone: &[(u32, &str, bool)]) -> Option<CodeUpdate> {
        let mut update = self.answer_changed(read, gone, &[])?;
        if let CodeUpdate::Read { marks: Some(fugue_hostlink::LineMarks::Ready { turn_id, .. }), .. } = &mut update {
            *turn_id = turn.into();
        }
        Some(update)
    }

    /// The same, with removed lines `gone`, each as the line it stood above, its old text and whether
    /// that was cut, and one added line at each of `added`. Lines are counted from 1.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer_changed(&self, read: FileRead, gone: &[(u32, &str, bool)], added: &[u32]) -> Option<CodeUpdate> {
        let gone = gone.iter().map(|&(line, text, cut)| fugue_hostlink::LineChange {
            kind: fugue_hostlink::ChangeKind::Deleted,
            start_line: line,
            line_count: 0,
            old_start_line: line,
            old_line_count: 1,
            old_text: text.into(),
            old_text_cut: cut,
        });
        let added = added.iter().map(|&line| fugue_hostlink::LineChange {
            kind: fugue_hostlink::ChangeKind::Added,
            start_line: line,
            line_count: 1,
            old_start_line: line,
            old_line_count: 0,
            old_text: "".into(),
            old_text_cut: false,
        });
        let changes: Vec<_> = gone.chain(added).collect();
        let marks = fugue_hostlink::LineMarks::Ready { turn_id: "turn".into(), changes: changes.into(), added: 0, removed: 0 };
        self.answer_with(read, marks)
    }

    /// The same, with marks that hold one added line at each of `lines`, counted from 1.
    #[cfg(any(test, feature = "test-support"))]
    pub fn answer_added(&self, read: FileRead, lines: &[u32]) -> Option<CodeUpdate> {
        self.answer_changed(read, &[], lines)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn answer_with(&self, read: FileRead, marks: LineMarks) -> Option<CodeUpdate> {
        let mut update = self.answer(Ok(read))?;
        if let CodeUpdate::Read { marks: held, .. } = &mut update {
            *held = Some(marks);
        }
        Some(update)
    }

    /// Takes in what the slot shows now: `open` when there is a Code slot, and the tabs.
    pub fn sync(&mut self, open: bool, code: &CodeState) -> Vec<CodeCommand> {
        let workspace = code.shown().filter(|_| open && !self.locked);
        let want = workspace.zip(code.active()).map(|(workspace, (_, tab))| FileAt {
            workspace_id: workspace.to_owned(),
            root: tab.root.clone(),
            path: tab.path.clone(),
        });
        let session = code.active().filter(|_| want.is_some()).and_then(|(_, tab)| tab.session_id.clone()).unwrap_or_default();
        let mut commands = Vec::new();
        if want != self.want {
            (self.want, self.shown, self.marks, self.failed) = (want, None, None, None);
            self.asker = next_token();
            self.ask = MarksAsk { session_id: session, full_old_line: 0 };
            commands.extend(self.reread());
        } else if session != self.ask.session_id {
            // Opened from another session: the marks are of its turn now. Those shown are of the old one, and the
            // answer is asked whole, as "unchanged" would bring none.
            self.marks = None;
            self.ask = MarksAsk { session_id: session, full_old_line: 0 };
            commands.extend(self.read(String::new()));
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
        (self.want, self.shown, self.marks, self.failed, self.named) = (None, None, None, None, None);
        self.asker = next_token();
        self.watch().into_iter().collect()
    }

    /// Reads the tab in view again: unchanged, the host does not send it. For a window that comes into focus, which is
    /// also how a file outside every root, that cannot be watched, is seen to have changed.
    pub fn reread(&self) -> Option<CodeCommand> {
        self.read(self.shown.as_ref().map(|read| read.stamp.clone()).unwrap_or_default())
    }

    fn read(&self, stamp: String) -> Option<CodeCommand> {
        let at = self.want.clone()?;
        Some(CodeCommand::Read { owner: self.owner, at, stamp, ask: self.ask.clone() })
    }

    /// Asks where a link written in the tab in view leads.
    pub fn follow(&self, destination: &str) -> Option<CodeCommand> {
        let at = self.want.clone()?;
        Some(CodeCommand::Follow { owner: self.asker, at, destination: destination.to_owned() })
    }

    /// Asks again about the file in view, at the click that would open it.
    pub fn check(&self) -> Option<CodeCommand> {
        let at = self.want.clone()?;
        let stamp = self.shown.as_ref().map(|read| read.stamp.clone()).unwrap_or_default();
        Some(CodeCommand::Check { owner: self.asker, at, stamp, ask: self.ask.clone() })
    }

    /// True for an answer to a link or a check this window asked for.
    pub fn owns(&self, update: &CodeUpdate) -> bool {
        matches!(update, CodeUpdate::Followed { owner, .. } | CodeUpdate::Checked { owner, .. } if *owner == self.asker)
    }

    /// The window closes: it holds no file any more. Sent even with a set on its way, since no later call will be; the
    /// link sends one window's sets in turn, so it reaches the host last.
    pub fn close(&mut self) -> Vec<CodeCommand> {
        (self.want, self.shown, self.marks, self.failed, self.named) = (None, None, None, None, None);
        self.asker = next_token();
        self.sending = Some(Vec::new());
        vec![CodeCommand::Watch { owner: self.owner, window_id: self.window_id.clone(), files: Vec::new() }]
    }

    /// The new name of a tab, to give to `CodeState::name` before the next sync.
    pub fn take_named(&mut self) -> Option<Renamed> {
        self.named.take()
    }

    /// A workspace to give to `CodeState::forget`: a read said it does not exist.
    pub fn take_gone(&mut self) -> Option<String> {
        self.gone.take()
    }

    pub fn apply(&mut self, update: &CodeUpdate) -> Vec<CodeCommand> {
        match update {
            CodeUpdate::Read { owner, seq, at, session, result, marks } => {
                // An answer of another window, for a tab no longer in view, older than one taken, or with the marks of
                // a session the tab is no longer opened from, says nothing.
                let other = *owner != self.owner || *session != self.ask.session_id;
                if other || self.want.as_ref() != Some(at) || *seq < self.seq {
                    return Vec::new();
                }
                self.seq = *seq;
                self.refused = None;
                match result {
                    Ok(read) => self.take(at, read, marks.as_ref()),
                    Err(failure) => {
                        // What is shown stays through a lost connection.
                        if failure.code != "unavailable" {
                            (self.shown, self.marks) = (None, None);
                        }
                        if failure.code == "workspace.not_found" {
                            self.gone = Some(at.workspace_id.clone());
                        }
                        self.failed = Some(failure.code.clone());
                    }
                }
                let again = self.ask_again();
                again.into_iter().chain(self.watch()).collect()
            }
            CodeUpdate::Watched { owner, files, result } => {
                if *owner != self.owner || self.sending.as_ref() != Some(files) {
                    return Vec::new();
                }
                self.sending = None;
                if std::mem::take(&mut self.stale) {
                    return self.watch().into_iter().collect();
                }
                if result.is_err() {
                    // What the host holds is not known. A newer set goes now; the same one waits.
                    (self.held, self.refused) = (None, Some(files.clone()));
                    return self.watch().into_iter().collect();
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
                // The host of a new connection holds no set of this window. A call on its way is still answered, so
                // the next one waits for it.
                self.refused = None;
                self.stale = self.sending.is_some();
                self.held = if self.stale { None } else { Some(Vec::new()) };
                self.reread().into_iter().chain(self.watch()).collect()
            }
            CodeUpdate::Followed { .. } | CodeUpdate::Checked { .. } => Vec::new(),
        }
    }

    /// Two long old texts can be opened before the first is answered, and the older answer is not taken: what is
    /// open and still cut is asked for. The one this answer was asked for is left.
    fn ask_again(&mut self) -> Option<CodeCommand> {
        let Some(FileMarks::Ready(lines)) = &self.marks else { return None };
        let asked = &self.asked_again;
        let line = lines.open_cut(|at| at == self.ask.full_old_line || asked.contains(&at))?;
        self.asked_again.insert(line);
        self.ask.full_old_line = line;
        self.reread()
    }

    fn take(&mut self, at: &FileAt, read: &FileRead, marks: Option<&LineMarks>) {
        self.failed = None;
        // "Unchanged" carries no marks: those shown are still of this content.
        if read.body != FileBody::Unchanged {
            self.marks = marks.map(|marks| FileMarks::read(marks, self.marks.as_ref()));
            self.shown = Some(read.clone());
        }
        let (root, path) = match read.root_name.as_str() {
            "" => (String::new(), read.resolved_path.clone()),
            root => (root.to_owned(), read.root_relative_path.clone()),
        };
        // A name the grid would not take would be read again for ever.
        if !is_name(&root, &path) {
            return;
        }
        let to = FileAt { root, path, ..at.clone() };
        if to != *at {
            let spelled = at.path == read.resolved_path || at.path.trim_start_matches("./") == to.path;
            self.want = Some(to.clone());
            self.named = Some(Renamed { from: at.clone(), to, spelled });
        }
    }

    /// The file to hear of: the one in view, once it is named by a root and a path below it, whether or not it can be
    /// read now, so that a file that is written again comes back by itself. A file outside every root cannot be
    /// watched, and a tab not in view is read again when it comes into view.
    fn wanted(&self) -> Vec<FileAt> {
        let named = |at: &&FileAt| !at.root.is_empty() && !at.path.starts_with(['/', '~']);
        self.want.iter().filter(named).cloned().collect()
    }

    /// The command that brings the host's set to what it should be, when it is not that and none is on its way.
    fn watch(&mut self) -> Option<CodeCommand> {
        let files = self.wanted();
        if self.sending.is_some() || self.held.as_ref() == Some(&files) || self.refused.as_ref() == Some(&files) {
            return None;
        }
        self.sending = Some(files.clone());
        Some(CodeCommand::Watch { owner: self.owner, window_id: self.window_id.clone(), files })
    }
}

#[cfg(test)]
#[path = "code_reads_tests.rs"]
mod tests;
