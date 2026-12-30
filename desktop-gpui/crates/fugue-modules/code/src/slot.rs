//! The state of one window's Code slot: what it reads, and the editor of the file in view.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_store::{CodeReads, CodeState, CodeUpdate, FileBody, FileRead, LinkVerdict, Renamed, SessionStore};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, SharedString, Subscription, Task, Window};
use ui_kit::{open_approved, reveal, CodeText, ContextMenu, HostApproval, LocalPath, Tween};

use crate::reading::{Reading, READING_MAX};
use crate::words;

/// A tab among those of every workspace: its workspace, root and path.
pub(crate) type TabKey = (String, String, String);

/// How long "Copied" stands on a code block.
const COPIED: std::time::Duration = std::time::Duration::from_secs(2);

/// What the person asked of the tabs; the window's grid owns them, so it carries these out and syncs the slot again.
///
/// A tab is named by its key (`tab_key`), never by its place: what asks may have been drawn before the tabs changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeAction {
    Activate(SharedString),
    Close(SharedString),
    CloseOthers(SharedString),
    Move {
        key: SharedString,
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
    key: TabKey,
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
    /// The reading view of each document read.
    pub(crate) readings: HashMap<TabKey, Reading>,
    /// The whole path of each file read, so that tabs of one name are told apart.
    pub(crate) resolved: HashMap<TabKey, String>,
    /// Why the link just clicked led nowhere, until another tab is in view.
    pub(crate) notice: Option<SharedString>,
    /// What the notice said last, for the bar that folds away.
    pub(crate) said: SharedString,
    pub(crate) notice_fold: Tween,
    pub(crate) notice_h: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
    /// The menu of a tab.
    pub(crate) menu: Entity<ContextMenu>,
    pub(crate) focus: FocusHandle,
    /// Ctrl/Cmd+A was pressed on a page: its source takes everything once it is drawn.
    select_all: bool,
    /// The code block just copied.
    pub(crate) copied: Arc<Mutex<Option<String>>>,
    copied_end: Option<Task<()>>,
    /// The tab whose named lines the view has not gone to yet.
    pending: Option<TabKey>,
    jumps: u64,
    /// The last tab has just closed: the strip stays while it folds away.
    pub(crate) emptied: Option<Task<()>>,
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
        Self {
            store,
            reads,
            code,
            editor: None,
            readings: HashMap::new(),
            resolved: HashMap::new(),
            notice: None,
            said: SharedString::default(),
            notice_fold: Tween::new(ui_kit::Follow::RESIZE),
            notice_h: Default::default(),
            menu: cx.new(ContextMenu::new),
            focus: cx.focus_handle(),
            select_all: false,
            copied: Arc::default(),
            copied_end: None,
            pending: None,
            jumps: 0,
            emptied: None,
            width: 0.0,
            open: false,
            locked: false,
            _store,
        }
    }

    /// The tab in view, among those of every workspace.
    pub(crate) fn active_key(&self) -> Option<TabKey> {
        let (_, tab) = self.code.active()?;
        Some((self.code.shown()?.to_owned(), tab.root.clone(), tab.path.clone()))
    }

    /// Takes in the grid's state: `open` when a slot shows the module, `locked` behind the vault gate. Called after
    /// each change of any of them.
    pub fn sync(&mut self, open: bool, locked: bool, code: &CodeState, cx: &mut Context<Self>) {
        if (open, locked) == (self.open, self.locked) && *code == self.code && code.jumps() == self.jumps {
            return;
        }
        let (was, had) = (self.active_key(), self.code.tabs().next().is_some());
        (self.open, self.locked, self.code) = (open, locked, code.clone());
        let now = self.active_key();
        if was != now {
            self.notice = None;
            // The page that leaves the screen keeps its place, and tints nothing when it is back.
            if let Some(page) = was.as_ref().and_then(|key| self.readings.get_mut(key)) {
                page.hold();
            }
        }
        if code.jumps() != self.jumps {
            self.jumps = code.jumps();
            self.pending.clone_from(&now);
        } else if self.pending != now {
            self.pending = None;
        }
        if had && code.tabs().next().is_none() && was.map(|key| key.0) == now_shown(code) {
            self.keep_strip(cx);
        }
        let mut commands = self.reads.set_locked(locked);
        commands.extend(self.reads.sync(open, code));
        self.store.read(cx).send_code(commands);
        if !open || locked {
            self.editor = None;
        }
        // Nothing of a file is held behind the vault gate; its tab keeps the line.
        if locked {
            self.readings.clear();
        }
        let held = |key: &TabKey| code.every_tab().any(|(ws, tab)| ws == key.0 && tab.root == key.1 && tab.path == key.2);
        self.readings.retain(|key, _| held(key));
        self.resolved.retain(|key, _| held(key));
        cx.notify();
    }

    fn keep_strip(&mut self, cx: &mut Context<Self>) {
        let folded = cx.background_executor().timer(ui_kit::HEIGHT_TIME);
        self.emptied = Some(cx.spawn(async move |this, cx| {
            folded.await;
            this.update(cx, |this, cx| {
                this.emptied = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Notes a code block as copied, for a moment.
    pub(crate) fn was_copied(&mut self, key: &str, cx: &mut Context<Self>) {
        *self.copied.lock().unwrap_or_else(PoisonError::into_inner) = Some(key.to_owned());
        let over = cx.background_executor().timer(COPIED);
        self.copied_end = Some(cx.spawn(async move |this, cx| {
            over.await;
            this.update(cx, |this, cx| {
                *this.copied.lock().unwrap_or_else(PoisonError::into_inner) = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// What takes the keys when the slot is to have them: the code, else the page. `None` with no file.
    pub fn focus_target(&self, cx: &App) -> Option<FocusHandle> {
        self.code.active()?;
        Some(match &self.editor {
            Some(shown) => shown.text.focus_handle(cx),
            None => self.focus.clone(),
        })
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
        // A late answer for a slot that was closed or locked since leads nowhere.
        let asked = (at.workspace_id.clone(), at.root.clone(), at.path.clone());
        if !self.open || self.locked || self.active_key() != Some(asked) {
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
        let key = |at: &fugue_store::FileAt| (at.workspace_id.clone(), at.root.clone(), at.path.clone());
        let (from, to) = (key(&renamed.from), key(&renamed.to));
        if let Some(shown) = self.editor.as_mut().filter(|shown| shown.key == from) {
            shown.key = to.clone();
        }
        if let Some(reading) = self.readings.remove(&from) {
            self.readings.insert(to.clone(), reading);
        }
        if self.pending.as_ref() == Some(&from) {
            self.pending = Some(to);
        }
        cx.emit(CodeAction::Renamed(renamed));
    }

    /// Reads the file in view again, for a window that comes into focus; unchanged, nothing is sent back.
    pub fn reread(&self, cx: &Context<Self>) {
        self.store.read(cx).send_code(self.reads.reread());
    }

    /// The file in the editor and the line at its top, for its tab to keep. `None` while the grid has named lines the
    /// view has not gone to (`jumps` is the grid's count): the old line would take their place.
    pub fn position(&self, jumps: u64, cx: &App) -> Option<(TabKey, u32)> {
        let key = match &self.editor {
            Some(shown) => shown.key.clone(),
            None => self.active_key()?,
        };
        if jumps != self.jumps || self.pending.as_ref() == Some(&key) {
            return None;
        }
        let line = match &self.editor {
            Some(shown) => shown.text.first_line(cx),
            None => self.readings.get(&key).filter(|_| self.reading()).and_then(Reading::line),
        };
        Some((key, line?))
    }

    /// True when the file in view is a document shown for reading.
    pub(crate) fn reading(&self) -> bool {
        let source = self.code.active().is_some_and(|(_, tab)| tab.source);
        !source && !self.too_long() && self.reads.shown().is_some_and(|read| words::is_document(&read.language))
    }

    /// True for a file too long to be drawn for reading.
    pub(crate) fn too_long(&self) -> bool {
        matches!(self.reads.shown(), Some(FileRead { body: FileBody::Text { content, .. }, .. }) if content.len() > READING_MAX)
    }

    pub(crate) fn select_all_in_source(&mut self, cx: &mut Context<Self>) {
        self.select_all = true;
        cx.emit(CodeAction::Source(true));
    }

    pub(crate) fn reading_of_view(&mut self) -> Option<&mut Reading> {
        let key = self.active_key()?;
        self.readings.get_mut(&key)
    }

    /// Fills the editor or the reading view of the file in view, and goes to the lines just named for it.
    pub(crate) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reading = self.reading();
        let key = self.active_key();
        let tab = self.code.active().map(|(_, tab)| tab.clone());
        let (Some(read), Some(tab), Some(key)) = (self.reads.shown(), tab, key) else {
            self.editor = None;
            return;
        };
        if !read.resolved_path.is_empty() {
            self.resolved.insert(key.clone(), read.resolved_path.clone());
        }
        let FileRead { body: FileBody::Text { content, .. }, language, stamp, .. } = read else {
            self.editor = None;
            return;
        };
        let lines = tab.line.filter(|_| self.pending.as_ref() == Some(&key)).map(|line| (line, tab.line_end.unwrap_or(line)));
        if lines.is_some() {
            self.pending = None;
        }
        if reading {
            self.editor = None;
            let page = self.readings.entry(key).or_insert_with(|| Reading::new(content, tab.scroll, cx));
            page.take(content, cx);
            if let Some((line, _)) = lines {
                page.go_to(line, self.jumps);
            }
            return;
        }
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
                // Keys go on working after a tab is changed by them.
                if self.focus.is_focused(window) {
                    window.focus(&text.focus_handle(cx), cx);
                }
                let _moved = text.on_change(cx, Self::moved);
                self.editor = Some(Shown { key, stamp: stamp.clone(), text, line: tab.scroll, _moved });
            }
        }
        if let (Some(lines), Some(shown)) = (lines, &mut self.editor) {
            shown.line = tab.scroll;
            shown.text.go_to(tab.scroll, lines, window, cx);
        }
        if let Some(shown) = self.editor.as_ref().filter(|_| self.select_all) {
            self.select_all = false;
            window.focus(&shown.text.focus_handle(cx), cx);
            shown.text.select_all(window, cx);
        }
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.editor else { return };
        let Some(line) = shown.text.first_line(cx).filter(|line| *line != shown.line) else { return };
        shown.line = line;
        cx.emit(CodeAction::Scrolled);
    }
}

/// The workspace whose tabs `code` shows.
fn now_shown(code: &CodeState) -> Option<String> {
    code.shown().map(str::to_owned)
}

#[cfg(test)]
#[path = "slot_tests.rs"]
mod tests;
