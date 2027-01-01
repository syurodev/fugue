//! The rules of the virtual list (FUG-449): which rows there are, where the keyboard cursor stands, what a key or a
//! click does, and what changed when the rows change. No drawing.
//!
//! The caller owns the data, the selection and what is expanded: it hands over the flat rows it wants shown (a folded
//! row's children are left out) and acts on the [`ListEvent`]s. Cursor and selection are held by key, so they stay on
//! their row while rows reorder.

use std::collections::HashMap;
use std::ops::Range;

use gpui::{Modifiers, Pixels, Point, SharedString};

/// One row, as the list needs to know it. What it shows is the caller's to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRow {
    /// Stable for as long as the thing it stands for, and unique among the rows.
    pub key: SharedString,
    /// How far it is indented.
    pub depth: u16,
    /// A group header: the rows after it, up to the next header, belong to it.
    pub group: bool,
    /// `Some(open)` for a row that folds and unfolds; it gets a chevron.
    pub expanded: Option<bool>,
    /// The cursor stops on it and a click acts on it.
    pub selectable: bool,
    /// A press does no more than choose it: no hand pointer says it opens something.
    pub selects_only: bool,
    /// What a screen reader says of it. With one the row is a tree item, with its open and selected states.
    pub spoken: Option<SharedString>,
}

impl ListRow {
    pub fn item(key: impl Into<SharedString>) -> Self {
        Self { key: key.into(), depth: 0, group: false, expanded: None, selectable: true, selects_only: false, spoken: None }
    }

    /// A group header. `expanded` is `None` for a group that does not fold.
    pub fn group(key: impl Into<SharedString>, expanded: Option<bool>) -> Self {
        Self { group: true, expanded, ..Self::item(key) }
    }

    pub fn depth(mut self, depth: u16) -> Self {
        self.depth = depth;
        self
    }

    pub fn expandable(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    pub fn selects_only(mut self) -> Self {
        self.selects_only = true;
        self
    }

    pub fn spoken(mut self, words: impl Into<SharedString>) -> Self {
        self.spoken = Some(words.into());
        self
    }

    /// A note or a placeholder: drawn, but the cursor goes past it.
    pub fn unselectable(mut self) -> Self {
        self.selectable = false;
        self
    }
}

/// What the user did. The list changes nothing the caller owns: the caller answers, usually with new rows or a new
/// selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListEvent {
    /// The cursor moved to this row, by a key or a click.
    Select(SharedString),
    /// Enter, Space or a click on an item. `modifiers` are those held (a Cmd/Ctrl click may open beside).
    Activate { key: SharedString, modifiers: Modifiers },
    /// The row asks to be folded (`expanded: false`) or unfolded.
    Toggle { key: SharedString, expanded: bool },
    /// The row's menu is asked for, by a right click or the menu key. `at` is where to open it, in the window.
    Menu { key: SharedString, at: Point<Pixels> },
}

/// A key the list answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Left,
    Right,
    Activate,
}

impl ListKey {
    /// The key of a keystroke. Enter passes with any modifier, so the caller can read it; every other key is left
    /// alone when a modifier is held.
    pub fn from_keystroke(key: &str, modifiers: Modifiers) -> Option<Self> {
        if key == "enter" {
            return Some(Self::Activate);
        }
        if modifiers.modified() {
            return None;
        }
        Some(match key {
            "up" | "k" => Self::Up,
            "down" | "j" => Self::Down,
            "pageup" => Self::PageUp,
            "pagedown" => Self::PageDown,
            "home" => Self::Home,
            "end" => Self::End,
            "left" => Self::Left,
            "right" => Self::Right,
            "space" => Self::Activate,
            _ => return None,
        })
    }
}

/// The rows with what is looked up in them, built once per change.
#[derive(Debug, Default)]
pub struct Rows {
    rows: Vec<ListRow>,
    index: HashMap<SharedString, usize>,
    /// The header rows, in order.
    groups: Vec<usize>,
    expandable: bool,
}

impl Rows {
    fn new(rows: Vec<ListRow>) -> Self {
        let mut index = HashMap::with_capacity(rows.len());
        let mut groups = Vec::new();
        let mut expandable = false;
        for (ix, row) in rows.iter().enumerate() {
            index.entry(row.key.clone()).or_insert(ix);
            if row.group {
                groups.push(ix);
            }
            expandable |= row.expanded.is_some() && !row.group;
        }
        Self { rows, index, groups, expandable }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, ix: usize) -> Option<&ListRow> {
        self.rows.get(ix)
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        self.index.get(key).copied()
    }

    /// The cursor can stand on the row of `key`.
    fn stops_on(&self, key: &str) -> bool {
        self.position(key).is_some_and(|ix| self.rows[ix].selectable)
    }

    /// An item other than a header folds, so items without a chevron keep its width and stay lined up.
    pub fn has_expandable_items(&self) -> bool {
        self.expandable
    }

    /// The header of the group row `ix` is in (itself, for a header).
    pub fn group_of(&self, ix: usize) -> Option<usize> {
        let after = self.groups.partition_point(|&g| g <= ix);
        after.checked_sub(1).map(|at| self.groups[at])
    }

    /// The first header after row `ix`.
    pub fn next_group(&self, ix: usize) -> Option<usize> {
        self.groups.get(self.groups.partition_point(|&g| g <= ix)).copied()
    }

    /// The row `ix` hangs under: the nearest one before it that is less deep, else (for an item) its group header.
    pub fn parent(&self, ix: usize) -> Option<usize> {
        let row = self.rows.get(ix)?;
        if row.depth > 0 {
            if let Some(at) = self.rows[..ix].iter().rposition(|r| r.depth < row.depth) {
                return Some(at);
            }
        }
        if row.group {
            None
        } else {
            self.group_of(ix)
        }
    }

    fn selectable_from(&self, from: usize, forward: bool) -> Option<usize> {
        let ok = |ix: &usize| self.rows[*ix].selectable;
        if forward {
            (from..self.rows.len()).find(ok)
        } else {
            (0..=from.min(self.rows.len().checked_sub(1)?)).rev().find(ok)
        }
    }
}

/// How the rows changed: the items in `old` were replaced by `new_len` others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub old: Range<usize>,
    pub new_len: usize,
}

/// The one range that differs between two lists of keys, `None` when they are the same.
fn splice_of(old: &[ListRow], new: &[ListRow]) -> Option<Splice> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a.key == b.key).count();
    let shorter = old.len().min(new.len()) - prefix;
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take(shorter).take_while(|(a, b)| a.key == b.key).count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    (old_end > prefix || new_end > prefix).then_some(Splice { old: prefix..old_end, new_len: new_end - prefix })
}

/// The rows, the cursor and the selection.
#[derive(Debug, Default)]
pub struct ListModel {
    rows: std::rc::Rc<Rows>,
    cursor: Option<SharedString>,
    selected: Option<SharedString>,
}

impl ListModel {
    /// The rows as they are now, cheap to keep for a frame.
    pub fn rows(&self) -> std::rc::Rc<Rows> {
        self.rows.clone()
    }

    pub fn cursor(&self) -> Option<&SharedString> {
        self.cursor.as_ref()
    }

    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    /// The caller's selection, which the cursor follows. It is kept while its row is not listed (folded away), so
    /// it lights up again when the row returns.
    pub fn set_selected(&mut self, key: Option<SharedString>) {
        if let Some(key) = key.as_ref().filter(|key| self.rows.stops_on(key)) {
            self.cursor = Some(key.clone());
        }
        self.selected = key;
    }

    /// Takes the new rows. A cursor whose row is gone moves to the nearest row that remains. Returns what changed in
    /// the list of keys.
    pub fn set_rows(&mut self, rows: Vec<ListRow>) -> Option<Splice> {
        if self.rows.rows == rows {
            return None;
        }
        let new = std::rc::Rc::new(Rows::new(rows));
        let old = std::mem::replace(&mut self.rows, new);
        let splice = splice_of(&old.rows, &self.rows.rows);
        if let Some(cursor) = self.cursor.take() {
            self.cursor = self.heir(&old, cursor);
        } else if let Some(selected) = self.selected.as_ref().filter(|key| self.rows.stops_on(key)) {
            self.cursor = Some(selected.clone());
        }
        splice
    }

    /// Where the cursor on `key` goes in the new rows.
    fn heir(&self, old: &Rows, key: SharedString) -> Option<SharedString> {
        if self.rows.stops_on(&key) {
            return Some(key);
        }
        let was = old.position(&key)?;
        // Folded away: the row that was folded takes it.
        let mut up = old.parent(was);
        while let Some(at) = up {
            if let Some(ix) = self.rows.position(&old.rows[at].key) {
                if self.rows.rows[ix].expanded == Some(false) && self.rows.rows[ix].selectable {
                    return Some(self.rows.rows[ix].key.clone());
                }
                break;
            }
            up = old.parent(at);
        }
        let stays = |at: usize| {
            let ix = self.rows.position(&old.rows.get(at)?.key)?;
            self.rows.rows[ix].selectable.then(|| self.rows.rows[ix].key.clone())
        };
        (1..old.len())
            .find_map(|d| stays(was + d).or_else(|| was.checked_sub(d).and_then(stays)))
            // Nothing of the old list is left: the same place in the new one.
            .or_else(|| {
                let at = was.min(self.rows.len().checked_sub(1)?);
                let ix = self.rows.selectable_from(at, true).or_else(|| self.rows.selectable_from(at, false))?;
                Some(self.rows.rows[ix].key.clone())
            })
    }

    /// Puts the cursor on the selection, or on the first row, if it is nowhere (the list got the focus).
    pub fn ensure_cursor(&mut self) {
        if self.cursor.is_some() {
            return;
        }
        let selected = self.selected.as_ref().filter(|key| self.rows.stops_on(key)).cloned();
        self.cursor = selected.or_else(|| self.rows.selectable_from(0, true).map(|ix| self.rows.rows[ix].key.clone()));
    }

    /// Moves the cursor to row `ix` and says so, if it was elsewhere.
    fn move_to(&mut self, ix: usize) -> Vec<ListEvent> {
        let key = self.rows.rows[ix].key.clone();
        if self.cursor.as_ref() == Some(&key) {
            return Vec::new();
        }
        self.cursor = Some(key.clone());
        vec![ListEvent::Select(key)]
    }

    /// What a key does. `page` is how many rows a page key moves over. `modifiers` go with an activation.
    pub fn press(&mut self, key: ListKey, page: usize, modifiers: Modifiers) -> Vec<ListEvent> {
        let rows = self.rows.clone();
        let Some(last) = rows.len().checked_sub(1) else { return Vec::new() };
        let at = self.cursor.as_ref().and_then(|c| rows.position(c));
        let page = page.max(1);
        let to = match (key, at) {
            (ListKey::Home, _) | (ListKey::Down | ListKey::PageDown, None) => rows.selectable_from(0, true),
            (ListKey::End, _) | (ListKey::Up | ListKey::PageUp, None) => rows.selectable_from(last, false),
            (ListKey::Down, Some(at)) => rows.selectable_from(at + 1, true),
            (ListKey::Up, Some(at)) => at.checked_sub(1).and_then(|from| rows.selectable_from(from, false)),
            (ListKey::PageDown, Some(at)) => {
                let want = (at + page).min(last);
                rows.selectable_from(want, true).or_else(|| rows.selectable_from(want, false))
            }
            (ListKey::PageUp, Some(at)) => {
                let want = at.saturating_sub(page);
                rows.selectable_from(want, false).or_else(|| rows.selectable_from(want, true))
            }
            (ListKey::Left, Some(at)) => {
                let row = &rows.rows[at];
                if row.expanded == Some(true) {
                    return vec![ListEvent::Toggle { key: row.key.clone(), expanded: false }];
                }
                rows.parent(at).filter(|&p| rows.rows[p].selectable)
            }
            (ListKey::Right, Some(at)) => {
                let row = &rows.rows[at];
                match row.expanded {
                    Some(false) => return vec![ListEvent::Toggle { key: row.key.clone(), expanded: true }],
                    Some(true) => rows.selectable_from(at + 1, true).filter(|&next| rows.parent(next) == Some(at)),
                    None => None,
                }
            }
            (ListKey::Activate, Some(at)) => return self.activate(at, modifiers),
            (ListKey::Left | ListKey::Right | ListKey::Activate, None) => None,
        };
        to.map(|ix| self.move_to(ix)).unwrap_or_default()
    }

    fn activate(&mut self, ix: usize, modifiers: Modifiers) -> Vec<ListEvent> {
        let row = &self.rows.rows[ix];
        let key = row.key.clone();
        match (row.group, row.expanded) {
            (true, Some(open)) => vec![ListEvent::Toggle { key, expanded: !open }],
            (true, None) => Vec::new(),
            (false, _) => vec![ListEvent::Activate { key, modifiers }],
        }
    }

    /// A click on the row of `key`: the cursor goes there, and the row acts as on Enter.
    pub fn click(&mut self, key: &str, modifiers: Modifiers) -> Vec<ListEvent> {
        let Some(ix) = self.rows.position(key).filter(|&ix| self.rows.rows[ix].selectable) else { return Vec::new() };
        let mut events = self.move_to(ix);
        events.extend(self.activate(ix, modifiers));
        events
    }

    /// The row of `key` is pointed at without acting on it, as by a right click: the cursor goes there.
    pub fn point_at(&mut self, key: &str) -> Vec<ListEvent> {
        let ix = self.rows.position(key).filter(|&ix| self.rows.rows[ix].selectable);
        ix.map(|ix| self.move_to(ix)).unwrap_or_default()
    }

    /// A press on the chevron of `key`.
    pub fn toggle(&self, key: &str) -> Option<ListEvent> {
        let row = self.rows.get(self.rows.position(key)?)?;
        Some(ListEvent::Toggle { key: row.key.clone(), expanded: !row.expanded? })
    }
}

#[cfg(test)]
#[path = "list_model_tests.rs"]
mod tests;
