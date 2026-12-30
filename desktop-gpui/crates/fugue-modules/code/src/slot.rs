//! The state of one window's Code slot: what it reads, and the editor of the file in view.

use std::collections::HashMap;

use fugue_store::{CodeReads, CodeState, CodeUpdate, FileBody, FileRead, LinkVerdict, Renamed, SessionStore};
use gpui::{Context, Entity, EventEmitter, ScrollHandle, SharedString, Subscription, Window};
use ui_kit::{open_approved, reveal, CodeText, HostApproval, LocalPath};

use crate::words;

/// What the person asked of the tabs; the window's grid owns them, so it carries these out and syncs the slot again.
#[derive(Clone, PartialEq, Eq)]
pub enum CodeAction {
    Activate(usize),
    Close(usize),
    Move {
        from: usize,
        to: usize,
    },
    /// Markdown shown as its source, or for reading.
    Source(bool),
    /// Show the tabs of another workspace.
    Workspace(String),
    /// A read has given the tab in view another name.
    Renamed(Renamed),
    /// A read says this workspace does not exist.
    Gone(String),
    /// Another line is at the top of the file in view: the place is to be saved.
    Scrolled,
    /// A link of the file in view leads to another file, at these lines.
    Open {
        path: String,
        line: Option<u32>,
        line_end: Option<u32>,
    },
}

/// The editor and the read it was filled from.
pub(crate) struct Shown {
    key: (String, String),
    stamp: String,
    pub(crate) text: CodeText,
    /// The line last told of, so that a scroll is told once per line.
    line: u32,
    _moved: Subscription,
}

pub struct CodeSlot {
    pub(crate) store: Entity<SessionStore>,
    pub(crate) reads: CodeReads,
    pub(crate) code: CodeState,
    pub(crate) editor: Option<Shown>,
    /// Where the person is in each document read, by root and path.
    pub(crate) scrolls: HashMap<(String, String), ScrollHandle>,
    /// Why the link just clicked led nowhere, until another tab is in view.
    pub(crate) notice: Option<SharedString>,
    /// The width the slot was last laid out with, in design pixels; 0 before the first layout.
    pub(crate) width: f32,
    open: bool,
    locked: bool,
    _store: Subscription,
}

impl EventEmitter<CodeAction> for CodeSlot {}

impl CodeSlot {
    pub fn new(window_id: &str, store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        let _store = cx.subscribe(&store, |this: &mut Self, _, update: &CodeUpdate, cx| {
            let commands = this.reads.apply(update);
            this.store.read(cx).send_code(commands);
            if let Some(renamed) = this.reads.take_named() {
                this.rename(renamed, cx);
            }
            if let Some(workspace) = this.reads.take_gone() {
                cx.emit(CodeAction::Gone(workspace));
            }
            if this.reads.owns(update) {
                this.followed(update, cx);
            }
            cx.notify();
        });
        let (reads, code) = (CodeReads::new(window_id), CodeState::default());
        Self { store, reads, code, editor: None, scrolls: HashMap::new(), notice: None, width: 0.0, open: false, locked: false, _store }
    }

    /// Takes in the grid's state: `open` when a slot shows the module, `locked` behind the vault gate. Called after
    /// each change of any of them.
    pub fn sync(&mut self, open: bool, locked: bool, code: &CodeState, cx: &mut Context<Self>) {
        if (open, locked) == (self.open, self.locked) && *code == self.code {
            return;
        }
        if code.active().map(|(_, tab)| &tab.path) != self.code.active().map(|(_, tab)| &tab.path) {
            self.notice = None;
        }
        (self.open, self.locked, self.code) = (open, locked, code.clone());
        let mut commands = self.reads.set_locked(locked);
        commands.extend(self.reads.sync(open, code));
        self.store.read(cx).send_code(commands);
        if !open || locked {
            self.editor = None;
        }
        self.scrolls.retain(|(root, path), _| code.tabs().any(|tab| tab.root == *root && tab.path == *path));
        cx.notify();
    }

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
    fn followed(&mut self, update: &CodeUpdate, cx: &mut Context<Self>) {
        let (CodeUpdate::Followed { at, .. } | CodeUpdate::Checked { at, .. }) = update else { return };
        if !self.code.active().is_some_and(|(_, tab)| tab.root == at.root && tab.path == at.path) {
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

    /// The window closes: nothing of it stays watched.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        let commands = self.reads.close();
        self.store.read(cx).send_code(commands);
    }

    /// The tab in view takes another name: what is drawn of it moves along, and the grid is told.
    fn rename(&mut self, renamed: Renamed, cx: &mut Context<Self>) {
        let from = (renamed.from.root.clone(), renamed.from.path.clone());
        let to = (renamed.to.root.clone(), renamed.to.path.clone());
        if let Some(shown) = self.editor.as_mut().filter(|shown| shown.key == from) {
            shown.key = to.clone();
        }
        if let Some(scroll) = self.scrolls.remove(&from) {
            self.scrolls.insert(to, scroll);
        }
        cx.emit(CodeAction::Renamed(renamed));
    }

    /// Reads the file in view again, for a window that comes into focus; unchanged, nothing is sent back.
    pub fn reread(&self, cx: &Context<Self>) {
        self.store.read(cx).send_code(self.reads.reread());
    }

    /// The root and path of the file in the editor and the line at its top, for the tab to keep.
    pub fn position(&self, cx: &gpui::App) -> Option<((String, String), u32)> {
        let shown = self.editor.as_ref()?;
        Some((shown.key.clone(), shown.text.first_line(cx)?))
    }

    /// True when the file in view is a document shown for reading.
    pub(crate) fn reading(&self) -> bool {
        let source = self.code.active().is_some_and(|(_, tab)| tab.source);
        !source && self.reads.shown().is_some_and(|read| words::is_document(&read.language))
    }

    /// Fills the editor when the file in view is shown as code and is not the one it holds.
    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reading = self.reading();
        let read = self.reads.shown().filter(|_| !reading);
        let at = self.code.active().map(|(_, tab)| (tab.clone(), (tab.root.clone(), tab.path.clone())));
        let (Some(FileRead { body: FileBody::Text { content, .. }, language, stamp, .. }), Some((tab, key))) = (read, at) else {
            self.editor = None;
            return;
        };
        match &mut self.editor {
            Some(shown) if shown.key == key && shown.stamp == *stamp => {}
            Some(shown) if shown.key == key => {
                // The file changed on disk: the person stays where they were.
                let line = shown.text.first_line(cx).unwrap_or(tab.scroll);
                shown.text.set(content, line, window, cx);
                shown.stamp.clone_from(stamp);
            }
            _ => {
                let text = CodeText::new(language, content, tab.scroll, window, cx);
                let _moved = text.on_change(cx, Self::moved);
                self.editor = Some(Shown { key, stamp: stamp.clone(), text, line: tab.scroll, _moved });
            }
        }
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.editor else { return };
        let Some(line) = shown.text.first_line(cx).filter(|line| *line != shown.line) else { return };
        shown.line = line;
        cx.emit(CodeAction::Scrolled);
    }
}
