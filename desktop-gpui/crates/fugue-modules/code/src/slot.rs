//! The state of one window's Code slot: what it reads, and the editor of the file in view.

use std::collections::HashMap;

use fugue_store::{CodeReads, CodeState, CodeUpdate, FileBody, FileRead, SessionStore};
use gpui::{Context, Entity, EventEmitter, ScrollHandle, Subscription, Window};
use ui_kit::CodeText;

use crate::words;

/// What the person asked of the tabs; the window's grid owns them, so it carries these out and syncs the slot again.
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

/// The editor and the read it was filled from.
pub(crate) struct Shown {
    key: (String, String),
    stamp: String,
    pub(crate) text: CodeText,
}

pub struct CodeSlot {
    pub(crate) store: Entity<SessionStore>,
    pub(crate) reads: CodeReads,
    pub(crate) code: CodeState,
    pub(crate) editor: Option<Shown>,
    /// Where the person is in each document read, by root and path.
    pub(crate) scrolls: HashMap<(String, String), ScrollHandle>,
    open: bool,
    _store: Subscription,
}

impl EventEmitter<CodeAction> for CodeSlot {}

impl CodeSlot {
    pub fn new(window_id: &str, store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        let _store = cx.subscribe(&store, |this: &mut Self, _, update: &CodeUpdate, cx| {
            let commands = this.reads.apply(update);
            this.store.read(cx).send_code(commands);
            cx.notify();
        });
        let (reads, code) = (CodeReads::new(window_id), CodeState::default());
        Self { store, reads, code, editor: None, scrolls: HashMap::new(), open: false, _store }
    }

    /// Takes in the grid's state: `open` when a slot shows the module. Called after each change of either.
    pub fn sync(&mut self, open: bool, code: &CodeState, cx: &mut Context<Self>) {
        if open == self.open && *code == self.code {
            return;
        }
        (self.open, self.code) = (open, code.clone());
        let commands = self.reads.sync(open, code);
        self.store.read(cx).send_code(commands);
        if !open {
            self.editor = None;
        }
        self.scrolls.retain(|(root, path), _| code.tabs().any(|tab| tab.root == *root && tab.path == *path));
        cx.notify();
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
                self.editor = Some(Shown { key, stamp: stamp.clone(), text });
            }
        }
    }
}
