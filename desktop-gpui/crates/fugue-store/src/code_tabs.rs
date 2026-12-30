//! The state of the Code module (FUG-496): the open files of each workspace, the workspace shown, and the bounds of both.
//!
//! Purpose: plain values and rules, so they are checked without a window. Paths and ids come from a transcript or a
//! stored document: they are only text here, never opened, and `Debug` never prints them.
//! Owner: the store layer. Callers: the layout document and, through the store, the Code module.

use std::collections::BTreeMap;
use std::fmt;

use crate::layout_doc::is_session_id;

/// How many lines stand above the line a click named.
const SEEN_ABOVE: u32 = 4;

/// The line at the top (0-based) that shows `line` (1-based) a little under it.
fn top_for(line: u32) -> u32 {
    line.saturating_sub(1).saturating_sub(SEEN_ABOVE)
}

/// The most tabs a workspace keeps; the one unused longest goes first.
pub const MAX_CODE_TABS: usize = 20;
/// The most workspaces whose tabs are kept.
const MAX_CODE_WORKSPACES: usize = 64;
const MAX_PATH_BYTES: usize = 4096;
const MAX_ROOT_NAME_BYTES: usize = 256;
/// The most bytes the tabs take in the layout document: its write limit less room for the grid around them.
const CODE_BYTES: usize = fugue_hostlink::MAX_LAYOUT_WRITE_BYTES - 4096;
/// The most other names of open files that are remembered.
const MAX_ALIASES: usize = 256;

#[path = "code_tabs_doc.rs"]
mod doc;

fn is_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
}

/// True for a name a tab can take.
pub(crate) fn is_name(root: &str, path: &str) -> bool {
    !path.is_empty() && is_text(path, MAX_PATH_BYTES) && is_text(root, MAX_ROOT_NAME_BYTES)
}

/// A count of this run only: two states that differ by nothing else hold the same files.
#[derive(Clone, Copy, Default, Eq)]
struct Jumps(u64);

impl PartialEq for Jumps {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// One open file. Its identity in a workspace is the root and the path; never its content.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CodeTab {
    /// The workspace root the path is relative to; empty for the first root and for an absolute path.
    pub root: String,
    pub path: String,
    /// The lines to mark, 1-based.
    pub line: Option<u32>,
    pub line_end: Option<u32>,
    /// The first line in view, 0-based.
    pub scroll: u32,
    /// Markdown shown as its source, not for reading.
    pub source: bool,
    /// The session the file was last opened from.
    pub session_id: Option<String>,
}

impl CodeTab {
    fn is_usable(&self) -> bool {
        is_name(&self.root, &self.path) && self.session_id.as_deref().is_none_or(is_session_id)
    }

    fn is_file(&self, root: &str, path: &str) -> bool {
        self.root == root && self.path == path
    }
}

/// The tabs of one workspace, in the order shown. It may hold none.
#[derive(Clone, Default, PartialEq, Eq)]
struct Shelf {
    /// Each tab with the tick of its last use.
    tabs: Vec<(CodeTab, u64)>,
    active: usize,
    used: u64,
}

impl Shelf {
    /// The inactive tab unused longest.
    fn oldest_inactive(&self) -> Option<usize> {
        let others = self.tabs.iter().enumerate().filter(|(i, _)| *i != self.active);
        others.min_by_key(|(_, (_, used))| *used).map(|(i, _)| i)
    }

    fn remove(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        // The tab shown stays shown; when it is the one removed, its right neighbour takes its place.
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }
}

/// The open files of every workspace and which workspace the slot shows. It is kept while the slot is closed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CodeState {
    shelves: BTreeMap<String, Shelf>,
    shown: Option<String>,
    tick: u64,
    /// How many opens have named a line: the view goes there on each new one. Not saved.
    jumps: Jumps,
    /// The other names a click has used for an open file, by workspace, root and path: learned from reads, not saved.
    aliases: BTreeMap<(String, String, String), (String, String)>,
    /// The tab the last open pushed out, until the file it opened has a name.
    bumped: Option<Bumped>,
}

/// A tab that gave way to one that may turn out to be a file already open: it comes back then.
#[derive(Clone, PartialEq, Eq)]
struct Bumped {
    workspace: String,
    /// The root and path of the tab that was opened.
    cause: (String, String),
    index: usize,
    tab: (CodeTab, u64),
}

impl CodeState {
    /// The workspace the slot shows.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    pub fn jumps(&self) -> u64 {
        self.jumps.0
    }

    /// Every open file of every workspace, with its workspace.
    pub fn every_tab(&self) -> impl Iterator<Item = (&str, &CodeTab)> {
        self.shelves.iter().flat_map(|(workspace, shelf)| shelf.tabs.iter().map(move |(tab, _)| (workspace.as_str(), tab)))
    }

    pub fn tabs(&self) -> impl ExactSizeIterator<Item = &CodeTab> {
        let tabs = self.shelf().map_or(&[][..], |shelf| &shelf.tabs);
        tabs.iter().map(|(tab, _)| tab)
    }

    /// The index and the tab in view.
    pub fn active(&self) -> Option<(usize, &CodeTab)> {
        let shelf = self.shelf()?;
        shelf.tabs.get(shelf.active).map(|(tab, _)| (shelf.active, tab))
    }

    fn shelf(&self) -> Option<&Shelf> {
        self.shelves.get(self.shown.as_deref()?)
    }

    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    /// Shows the tabs of `workspace`.
    pub fn show(&mut self, workspace: &str) {
        if !is_session_id(workspace) {
            return;
        }
        let tick = self.next_tick();
        self.shelves.entry(workspace.to_owned()).or_default().used = tick;
        self.shown = Some(workspace.to_owned());
        while self.shelves.len() > MAX_CODE_WORKSPACES {
            let Some(oldest) = self.oldest_hidden() else { break };
            self.shelves.remove(&oldest);
        }
        self.fit();
    }

    /// Shows `workspace` with `tab` in view: the tab of that file when it is open, which takes the new lines and
    /// session, else a new one at the end. False when a value is out of bounds.
    pub fn open(&mut self, workspace: &str, mut tab: CodeTab) -> bool {
        // A name a read has resolved before opens its tab at once, with no second tab on the way.
        if let Some((root, path)) = self.aliases.get(&(workspace.to_owned(), tab.root.clone(), tab.path.clone())) {
            (tab.root, tab.path) = (root.clone(), path.clone());
        }
        if !is_session_id(workspace) || !tab.is_usable() {
            return false;
        }
        self.show(workspace);
        self.jumps.0 += u64::from(tab.line.is_some());
        let tick = self.next_tick();
        let shelf = self.shelves.entry(workspace.to_owned()).or_default();
        if let Some(index) = shelf.tabs.iter().position(|(held, _)| held.is_file(&tab.root, &tab.path)) {
            if let Some((held, used)) = shelf.tabs.get_mut(index) {
                // A click that names no line leaves the place where the person was.
                if let Some(line) = tab.line {
                    (held.line, held.line_end, held.scroll) = (tab.line, tab.line_end, top_for(line));
                }
                held.session_id = tab.session_id.or(held.session_id.take());
                *used = tick;
            }
            shelf.active = index;
            self.fit();
            return true;
        }
        if let Some(line) = tab.line {
            tab.scroll = top_for(line);
        }
        let cause = (tab.root.clone(), tab.path.clone());
        shelf.tabs.push((tab, tick));
        shelf.active = shelf.tabs.len() - 1;
        self.bumped = None;
        if shelf.tabs.len() > MAX_CODE_TABS {
            if let Some((index, tab)) = shelf.oldest_inactive().and_then(|at| Some((at, shelf.tabs.get(at)?.clone()))) {
                shelf.remove(index);
                self.bumped = Some(Bumped { workspace: workspace.to_owned(), cause, index, tab });
            }
        }
        self.fit();
        true
    }

    /// Takes in what a read says the tab (`root`, `path`) is: the file `named` by its root and its path below it, or
    /// by its real path outside every root. The tab takes that name; where a tab of that name is open already, the two
    /// become one, with the newer click's lines, and the one in view stays in view. `spelled` is true when the tab's
    /// path is only another way of writing the file's, not a link to it: a click on it opens the file at once.
    pub fn name(&mut self, workspace: &str, root: &str, path: &str, named: (&str, &str), spelled: bool) {
        let (to_root, to_path) = named;
        if !is_name(to_root, to_path) || (root == to_root && path == to_path) {
            return;
        }
        let bumped = self.bumped.take_if(|b| b.workspace == workspace && b.cause.0 == root && b.cause.1 == path);
        let Some(shelf) = self.shelves.get_mut(workspace) else { return };
        let Some(mut from) = shelf.tabs.iter().position(|(tab, _)| tab.is_file(root, path)) else { return };
        // The file was open all along: the tab its new spelling pushed out comes back.
        let open = shelf.tabs.iter().any(|(tab, _)| tab.is_file(to_root, to_path));
        if let Some(bumped) = bumped.filter(|b| open || b.tab.0.is_file(to_root, to_path)) {
            let at = bumped.index.min(shelf.tabs.len());
            shelf.tabs.insert(at, bumped.tab);
            from += usize::from(at <= from);
            shelf.active += usize::from(at <= shelf.active);
        }
        if spelled {
            if self.aliases.len() >= MAX_ALIASES {
                self.aliases.clear();
            }
            self.aliases.insert((workspace.to_owned(), root.to_owned(), path.to_owned()), (to_root.to_owned(), to_path.to_owned()));
        }
        let Some(into) = shelf.tabs.iter().position(|(tab, _)| tab.is_file(to_root, to_path)) else {
            if let Some((tab, _)) = shelf.tabs.get_mut(from) {
                (tab.root, tab.path) = (to_root.to_owned(), to_path.to_owned());
            }
            return;
        };
        let Some((gone, used)) = shelf.tabs.get(from).cloned() else { return };
        let was_active = shelf.active == from;
        if let Some((tab, held)) = shelf.tabs.get_mut(into) {
            if used > *held && gone.line.is_some() {
                (tab.line, tab.line_end, tab.scroll) = (gone.line, gone.line_end, gone.scroll);
            }
            if used > *held {
                tab.session_id = gone.session_id.or(tab.session_id.take());
                *held = used;
            }
        }
        shelf.remove(from);
        if was_active {
            shelf.active = if from < into { into - 1 } else { into };
        }
    }

    /// Holds the tabs inside `CODE_BYTES`: what goes is the tab used longest ago of a workspace that is not shown,
    /// and with its last tab the workspace. The one shown keeps its tabs.
    fn fit(&mut self) {
        while self.bytes() > CODE_BYTES {
            let hidden = self.shelves.iter().filter(|(id, _)| self.shown.as_ref() != Some(*id));
            let tab = hidden.clone().flat_map(|(id, shelf)| shelf.tabs.iter().enumerate().map(move |(i, t)| (t.1, id, i)));
            let oldest = tab.min().map(|(_, id, index)| (id.clone(), index));
            match oldest {
                Some((id, index)) => {
                    if let Some(shelf) = self.shelves.get_mut(&id) {
                        shelf.remove(index);
                        if shelf.tabs.is_empty() {
                            self.shelves.remove(&id);
                        }
                    }
                }
                None => {
                    let Some(empty) = self.oldest_hidden() else { break };
                    self.shelves.remove(&empty);
                }
            }
        }
    }

    fn edit(&mut self, change: impl FnOnce(&mut Shelf)) {
        if let Some(shelf) = self.shown.as_ref().and_then(|shown| self.shelves.get_mut(shown)) {
            change(shelf);
        }
    }

    pub fn activate(&mut self, index: usize) {
        let tick = self.next_tick();
        self.edit(|shelf| {
            if let Some((_, used)) = shelf.tabs.get_mut(index) {
                *used = tick;
                shelf.active = index;
            }
        });
    }

    /// Closes a tab of the workspace shown; closing the last leaves the workspace shown and empty.
    pub fn close(&mut self, index: usize) {
        self.edit(|shelf| shelf.remove(index));
    }

    /// Puts the tab at `from` where `to` is; the tab in view stays in view.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        self.edit(|shelf| {
            if from < shelf.tabs.len() && to < shelf.tabs.len() {
                let tab = shelf.tabs.remove(from);
                shelf.tabs.insert(to, tab);
                shelf.active = match shelf.active {
                    at if at == from => to,
                    at if from < at && at <= to => at - 1,
                    at if to <= at && at < from => at + 1,
                    at => at,
                };
            }
        });
    }

    /// Keeps where the person is in the tab in view.
    pub fn set_scroll(&mut self, line: u32) {
        self.edit(|shelf| {
            if let Some((tab, _)) = shelf.tabs.get_mut(shelf.active) {
                tab.scroll = line;
            }
        });
    }

    pub fn set_source(&mut self, source: bool) {
        self.edit(|shelf| {
            if let Some((tab, _)) = shelf.tabs.get_mut(shelf.active) {
                tab.source = source;
            }
        });
    }

    /// A workspace that is deleted takes its tabs; when it was shown, the one used last takes its place.
    pub fn forget(&mut self, workspace: &str) {
        self.shelves.remove(workspace);
        if self.shown.as_deref() == Some(workspace) {
            self.shown = self.shelves.iter().max_by_key(|(_, shelf)| shelf.used).map(|(id, _)| id.clone());
        }
    }

    fn oldest_hidden(&self) -> Option<String> {
        let hidden = self.shelves.iter().filter(|(id, _)| self.shown.as_ref() != Some(*id));
        hidden.min_by_key(|(_, shelf)| shelf.used).map(|(id, _)| id.clone())
    }
}

impl fmt::Debug for CodeTab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodeTab").finish_non_exhaustive()
    }
}

impl fmt::Debug for CodeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodeState").field("workspaces", &self.shelves.len()).field("tabs", &self.tabs().len()).finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "code_tabs_tests.rs"]
mod tests;
