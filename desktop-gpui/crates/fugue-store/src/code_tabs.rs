//! The state of the Code module (FUG-496): the open files of each workspace, the workspace shown, and the bounds of both.
//!
//! Purpose: plain values and rules, so they are checked without a window. Paths and ids come from a transcript or a
//! stored document: they are only text here, never opened, and `Debug` never prints them.
//! Owner: the store layer. Callers: the layout document and, through the store, the Code module.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{json, Map, Value};

use crate::layout_doc::is_session_id;

/// The most tabs a workspace keeps; the one unused longest goes first.
/// How many lines stand above the line a click named.
const SEEN_ABOVE: u32 = 4;

pub const MAX_CODE_TABS: usize = 20;
/// The most workspaces whose tabs are kept.
const MAX_CODE_WORKSPACES: usize = 64;
const MAX_PATH_BYTES: usize = 4096;
const MAX_ROOT_NAME_BYTES: usize = 256;

fn is_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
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
        !self.path.is_empty()
            && is_text(&self.path, MAX_PATH_BYTES)
            && is_text(&self.root, MAX_ROOT_NAME_BYTES)
            && self.session_id.as_deref().is_none_or(is_session_id)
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
}

impl CodeState {
    /// The workspace the slot shows.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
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
    }

    /// Shows `workspace` with `tab` in view: the tab of that file when it is open, which takes the new lines and
    /// session, else a new one at the end. False when a value is out of bounds.
    pub fn open(&mut self, workspace: &str, tab: CodeTab) -> bool {
        if !is_session_id(workspace) || !tab.is_usable() {
            return false;
        }
        self.show(workspace);
        let tick = self.next_tick();
        let shelf = self.shelves.entry(workspace.to_owned()).or_default();
        if let Some(index) = shelf.tabs.iter().position(|(held, _)| held.is_file(&tab.root, &tab.path)) {
            if let Some((held, used)) = shelf.tabs.get_mut(index) {
                // A click that names no line leaves the place where the person was.
                if let Some(line) = tab.line {
                    (held.line, held.line_end, held.scroll) = (tab.line, tab.line_end, line.saturating_sub(SEEN_ABOVE));
                }
                held.session_id = tab.session_id.or(held.session_id.take());
                *used = tick;
            }
            shelf.active = index;
            return true;
        }
        let mut tab = tab;
        if let Some(line) = tab.line {
            tab.scroll = line.saturating_sub(SEEN_ABOVE);
        }
        shelf.tabs.push((tab, tick));
        shelf.active = shelf.tabs.len() - 1;
        if shelf.tabs.len() > MAX_CODE_TABS {
            if let Some(index) = shelf.oldest_inactive() {
                shelf.remove(index);
            }
        }
        true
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

    /// Gives up the thing least missed, for a document that is too large: an inactive tab of the workspace used
    /// longest ago, then such a workspace, then the inactive tabs of the one shown, then its last tab. False when
    /// there is nothing left to give up.
    pub(crate) fn shrink(&mut self) -> bool {
        let shown = self.shown.clone();
        let mut hidden: Vec<(u64, String)> =
            self.shelves.iter().filter(|(id, _)| shown.as_ref() != Some(*id)).map(|(id, shelf)| (shelf.used, id.clone())).collect();
        hidden.sort_unstable();
        for (_, id) in &hidden {
            if let Some(shelf) = self.shelves.get_mut(id) {
                if let Some(index) = shelf.oldest_inactive() {
                    shelf.remove(index);
                    return true;
                }
            }
        }
        if let Some((_, id)) = hidden.first() {
            self.shelves.remove(id);
            return true;
        }
        let Some(shelf) = shown.and_then(|id| self.shelves.get_mut(&id)) else { return false };
        match shelf.oldest_inactive().or_else(|| (!shelf.tabs.is_empty()).then_some(0)) {
            Some(index) => {
                shelf.remove(index);
                true
            }
            None => false,
        }
    }

    /// The part of the layout document that keeps this state; `None` when there is nothing to keep.
    pub(crate) fn to_value(&self) -> Option<Value> {
        let shown = self.shown.as_ref()?;
        let workspaces: Vec<Value> = self
            .shelves
            .iter()
            .map(|(id, shelf)| {
                let tabs: Vec<Value> = shelf.tabs.iter().map(|(tab, used)| tab_value(tab, *used)).collect();
                json!({"id": id, "active": shelf.active, "used": shelf.used, "tabs": tabs})
            })
            .collect();
        Some(json!({"shown": shown, "workspaces": workspaces}))
    }

    /// Reads what `to_value` wrote. The text is from disk: what is out of bounds is left out, never a failure.
    pub(crate) fn from_value(value: &Value) -> Self {
        let mut state = Self::default();
        let workspaces = value.get("workspaces").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        for held in workspaces.iter().take(MAX_CODE_WORKSPACES) {
            let Some(id) = held.get("id").and_then(Value::as_str).filter(|id| is_session_id(id)) else { continue };
            let mut shelf = Shelf { used: number(held, "used"), ..Shelf::default() };
            let tabs = held.get("tabs").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            for (tab, used) in tabs.iter().filter_map(read_tab).take(MAX_CODE_TABS) {
                if !shelf.tabs.iter().any(|(held, _)| held.is_file(&tab.root, &tab.path)) {
                    shelf.tabs.push((tab, used));
                }
            }
            shelf.active = usize::try_from(number(held, "active")).unwrap_or(0).min(shelf.tabs.len().saturating_sub(1));
            state.tick = shelf.tabs.iter().map(|(_, used)| *used).chain([state.tick, shelf.used]).max().unwrap_or(0);
            state.shelves.insert(id.to_owned(), shelf);
        }
        // A stored tick near the end would overflow the next one.
        state.tick = state.tick.min(u64::MAX / 2);
        let shown = value.get("shown").and_then(Value::as_str);
        state.shown = shown.filter(|id| state.shelves.contains_key(*id)).map(str::to_owned);
        state
    }
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn tab_value(tab: &CodeTab, used: u64) -> Value {
    let mut out = Map::new();
    out.insert("path".to_owned(), json!(tab.path));
    out.insert("used".to_owned(), json!(used));
    if !tab.root.is_empty() {
        out.insert("root".to_owned(), json!(tab.root));
    }
    let numbers = [("line", tab.line), ("line_end", tab.line_end), ("scroll", Some(tab.scroll).filter(|line| *line != 0))];
    for (key, value) in numbers {
        if let Some(value) = value {
            out.insert(key.to_owned(), json!(value));
        }
    }
    if tab.source {
        out.insert("source".to_owned(), json!(true));
    }
    if let Some(session) = &tab.session_id {
        out.insert("session_id".to_owned(), json!(session));
    }
    Value::Object(out)
}

fn read_tab(value: &Value) -> Option<(CodeTab, u64)> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let line = |key: &str| value.get(key).and_then(Value::as_u64).and_then(|line| u32::try_from(line).ok());
    let tab = CodeTab {
        root: text("root").unwrap_or_default(),
        path: text("path")?,
        line: line("line"),
        line_end: line("line_end"),
        scroll: line("scroll").unwrap_or(0),
        source: value.get("source").and_then(Value::as_bool).unwrap_or(false),
        session_id: text("session_id").filter(|id| is_session_id(id)),
    };
    tab.is_usable().then(|| (tab, number(value, "used")))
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
