//! The slot grid's state: up to three columns of up to two rows, each cell one slot of a module kind, with one
//! active slot, at most one maximized slot and a weight per column and per row. A Session slot shows one session
//! (`grid_sessions.rs`) and a File or Memory slot holds a payload (`grid_payload.rs`), one slot per owner; every
//! other module kind is one entity, open in at most one slot.
//!
//! Purpose: pure UI state with no drawing, so every layout rule (the limits, close, move, presets, resize) is
//! checked without a window. Every operation that can be refused says so in a `can_*` twin and by its result.
//! Owner: the store layer (FUG-429).
//! Callers: `fugue-app` (the frame's grid view, the rail, the title bar's Arrange layout menu and the keys).

use std::collections::HashMap;
use std::sync::Arc;

use crate::code_tabs::CodeState;
use crate::grid_types::{
    clamp_pair, normalize_columns, normalize_rows, Cell, Column, Direction, Opened, Preset, Slot, SlotId, SlotKind, Split, MAX_COLUMNS,
    MAX_ROWS,
};
use crate::slot_payload::SlotPayload;

#[derive(Clone, PartialEq)]
pub struct GridModel {
    columns: Vec<Column>,
    active: SlotId,
    maximized: Option<SlotId>,
    next_id: u32,
    /// The session each Session slot shows; a Session slot without an entry shows none (`grid_sessions.rs`).
    sessions: HashMap<SlotId, String>,
    /// The session a slot showed before it changed module, for when it is a Session slot again (`grid_sessions.rs`).
    left: HashMap<SlotId, String>,
    /// What each File and Memory slot holds; shared, so a copy of the grid copies no tab (`grid_payload.rs`).
    payloads: HashMap<SlotId, Arc<SlotPayload>>,
    /// The open files of the Code module. They belong to the window, not to a slot: closing the slot keeps them.
    code: CodeState,
}

impl Default for GridModel {
    fn default() -> Self {
        Self::new()
    }
}

impl GridModel {
    /// The first layout: one column, one row, the Session.
    pub fn new() -> Self {
        let slot = Slot { id: SlotId(1), kind: SlotKind::Session };
        Self {
            columns: vec![Column { weight: 1.0, rows: vec![Cell { slot, weight: 1.0 }] }],
            active: slot.id,
            maximized: None,
            next_id: 2,
            code: CodeState::default(),
            sessions: HashMap::new(),
            left: HashMap::new(),
            payloads: HashMap::new(),
        }
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Every slot in reading order: the first column top to bottom, then the next.
    pub fn slots(&self) -> Vec<Slot> {
        self.columns.iter().flat_map(|c| c.rows.iter().map(|cell| cell.slot)).collect()
    }

    pub fn slot(&self, id: SlotId) -> Option<Slot> {
        self.slots().into_iter().find(|s| s.id == id)
    }

    /// The slot's column and row.
    pub fn position(&self, id: SlotId) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(c, col)| col.rows.iter().position(|cell| cell.slot.id == id).map(|r| (c, r)))
    }

    pub fn active(&self) -> SlotId {
        self.active
    }

    /// The active slot's kind: what the rail marks as selected.
    pub fn active_kind(&self) -> SlotKind {
        self.slot(self.active).map_or(SlotKind::Empty, |s| s.kind)
    }

    pub fn maximized(&self) -> Option<SlotId> {
        self.maximized
    }

    pub fn is_open(&self, kind: SlotKind) -> bool {
        self.slots().iter().any(|s| s.kind == kind)
    }

    /// The preset the layout is exactly, whatever its slots hold; `None` for a custom one.
    pub fn preset(&self) -> Option<Preset> {
        [Preset::OneUp, Preset::TwoUp, Preset::TwoByTwo]
            .into_iter()
            .find(|p| self.columns.len() == p.shape().0 && self.columns.iter().all(|c| c.rows.len() == p.shape().1))
    }

    /// Makes `id` active; while a slot is maximized the maximized one follows, so the active slot is always drawn.
    fn activate(&mut self, id: SlotId) {
        self.active = id;
        if self.maximized.is_some() {
            self.maximized = Some(id);
        }
    }

    pub fn focus(&mut self, id: SlotId) -> bool {
        if self.slot(id).is_none() {
            return false;
        }
        self.activate(id);
        true
    }

    /// Focuses the slot at `index` in reading order.
    pub fn focus_nth(&mut self, index: usize) -> bool {
        match self.slots().get(index) {
            Some(slot) => self.focus(slot.id),
            None => false,
        }
    }

    pub fn can_split(&self, id: SlotId, split: Split) -> bool {
        match (self.position(id), split) {
            (None, _) => false,
            (Some(_), Split::Right) => self.columns.len() < MAX_COLUMNS,
            (Some((c, _)), Split::Down) => self.columns[c].rows.len() < MAX_ROWS,
        }
    }

    /// Splits beside or under `id`. The new slot is `Empty`, takes half of the room and becomes active; a
    /// maximized slot is restored so the new one shows. Refused at the column and row limits.
    pub fn split(&mut self, id: SlotId, split: Split) -> Option<SlotId> {
        if !self.can_split(id, split) {
            return None;
        }
        let (c, r) = self.position(id)?;
        let fresh = Slot { id: SlotId(self.next_id), kind: SlotKind::Empty };
        self.next_id += 1;
        match split {
            Split::Right => {
                let half = self.columns[c].weight / 2.0;
                self.columns[c].weight = half;
                self.columns.insert(c + 1, Column { weight: half, rows: vec![Cell { slot: fresh, weight: 1.0 }] });
                normalize_columns(&mut self.columns);
            }
            Split::Down => {
                let column = &mut self.columns[c];
                let half = column.rows[r].weight / 2.0;
                column.rows[r].weight = half;
                column.rows.insert(r + 1, Cell { slot: fresh, weight: half });
                normalize_rows(column);
            }
        }
        self.maximized = None;
        self.active = fresh.id;
        Some(fresh.id)
    }

    /// False for the one slot that is already `Empty`: there is nothing left to close.
    pub fn can_close(&self, id: SlotId) -> bool {
        match self.slot(id) {
            None => false,
            Some(slot) => self.slots().len() > 1 || slot.kind != SlotKind::Empty,
        }
    }

    /// Closes `id`. The last slot cannot go: it becomes `Empty`. Otherwise its room goes to its neighbours and
    /// the active slot moves to the one before it in reading order (or the one after, for the first).
    pub fn close(&mut self, id: SlotId) -> bool {
        if !self.can_close(id) {
            return false;
        }
        let order = self.slots();
        if order.len() == 1 {
            self.columns[0].rows[0].slot.kind = SlotKind::Empty;
            self.maximized = None;
            self.active = id;
            self.prune_sessions();
            return true;
        }
        let Some((c, r)) = self.position(id) else { return false };
        let at = order.iter().position(|s| s.id == id).unwrap_or(0);
        self.columns[c].rows.remove(r);
        if self.columns[c].rows.is_empty() {
            self.columns.remove(c);
            normalize_columns(&mut self.columns);
        } else {
            normalize_rows(&mut self.columns[c]);
        }
        if self.maximized == Some(id) {
            self.maximized = None;
        }
        let fallback = if at > 0 { order[at - 1].id } else { order[1].id };
        let next = if self.active == id { fallback } else { self.active };
        self.activate(next);
        self.prune_sessions();
        true
    }

    /// A lone slot has nothing to be maximized over.
    pub fn can_maximize(&self, id: SlotId) -> bool {
        self.slot(id).is_some() && (self.maximized == Some(id) || self.slots().len() > 1)
    }

    /// Maximizes `id` (and makes it active), or restores the grid when it already is the maximized one.
    pub fn toggle_maximize(&mut self, id: SlotId) -> bool {
        if !self.can_maximize(id) {
            return false;
        }
        if self.maximized == Some(id) {
            self.maximized = None;
        } else {
            self.active = id;
            self.maximized = Some(id);
        }
        true
    }

    /// The cell a move goes to: the neighbour in that direction, in the same row or the last one of a shorter column.
    fn neighbour(&self, id: SlotId, direction: Direction) -> Option<(usize, usize)> {
        let (c, r) = self.position(id)?;
        let reach = |col: usize| Some((col, r.min(self.columns[col].rows.len() - 1)));
        match direction {
            Direction::Left if c > 0 => reach(c - 1),
            Direction::Right if c + 1 < self.columns.len() => reach(c + 1),
            Direction::Up if r > 0 => Some((c, r - 1)),
            Direction::Down if r + 1 < self.columns[c].rows.len() => Some((c, r + 1)),
            _ => None,
        }
    }

    pub fn can_move(&self, id: SlotId, direction: Direction) -> bool {
        self.neighbour(id, direction).is_some()
    }

    fn swap(&mut self, from: (usize, usize), to: (usize, usize)) {
        let a = self.columns[from.0].rows[from.1].slot;
        let b = self.columns[to.0].rows[to.1].slot;
        self.columns[from.0].rows[from.1].slot = b;
        self.columns[to.0].rows[to.1].slot = a;
    }

    /// Swaps `id` with its neighbour; the cells keep their sizes, the slots change cells. The slot becomes active.
    pub fn move_slot(&mut self, id: SlotId, direction: Direction) -> bool {
        let (Some(from), Some(to)) = (self.position(id), self.neighbour(id, direction)) else { return false };
        self.swap(from, to);
        self.activate(id);
        true
    }

    pub fn can_make_main(&self, id: SlotId) -> bool {
        self.position(id).is_some_and(|p| p != (0, 0))
    }

    /// Swaps `id` with the slot in the first column's first row.
    pub fn make_main(&mut self, id: SlotId) -> bool {
        match self.position(id) {
            Some(from) if from != (0, 0) => {
                self.swap(from, (0, 0));
                self.activate(id);
                true
            }
            _ => false,
        }
    }

    /// Lays the grid out as `preset`. Slots that show a module keep their kind, in reading order; the rest of
    /// the cells are `Empty` (an `Empty` slot that exists is reused before a new one is made). A maximized slot
    /// is restored. More kinds than cells: the last ones are closed (never the active one), and the rail opens them again.
    pub fn apply_preset(&mut self, preset: Preset) {
        let (cols, rows) = preset.shape();
        let old = self.slots();
        let (mut shown, spare): (Vec<Slot>, Vec<Slot>) = old.iter().partition(|s| s.kind != SlotKind::Empty);
        // The slot the user is in keeps its module even when the layout has fewer cells than modules: it takes the
        // last cell instead of being cut.
        let cells = cols * rows;
        if let Some(at) = shown.iter().position(|s| s.id == self.active).filter(|at| *at >= cells) {
            let active = shown.remove(at);
            shown.insert(cells - 1, active);
        }
        let mut pool = shown.into_iter().chain(spare);
        let mut columns = Vec::with_capacity(cols);
        for _ in 0..cols {
            let mut cells = Vec::with_capacity(rows);
            for _ in 0..rows {
                let slot = pool.next().unwrap_or_else(|| {
                    self.next_id += 1;
                    Slot { id: SlotId(self.next_id - 1), kind: SlotKind::Empty }
                });
                cells.push(Cell { slot, weight: 1.0 });
            }
            columns.push(Column { weight: 1.0, rows: cells });
        }
        self.columns = columns;
        self.maximized = None;
        if self.slot(self.active).is_none() {
            self.active = self.columns[0].rows[0].slot.id;
        }
        self.prune_sessions();
    }

    /// Opens `kind` next to what the user is looking at, so the active slot is not lost (a link in the transcript
    /// opens the Inbox this way). In order: the slot that already shows it is focused; else the first `Empty` slot
    /// takes it; else the active slot is split to the right and the new slot takes it; only when the grid is full
    /// does it replace the active slot.
    pub fn open_beside_active(&mut self, kind: SlotKind) -> Opened {
        if kind == SlotKind::Empty || kind.needs_payload() {
            return Opened::Refused;
        }
        // Already open: focus it, and do not make room for a slot that would stay empty. A Session slot may repeat.
        if let Some(open) = self.slots().iter().find(|s| s.kind == kind && !kind.can_repeat()) {
            let id = open.id;
            self.activate(id);
            return Opened::Focused(id);
        }
        let target = match self.slots().iter().find(|s| s.kind == SlotKind::Empty) {
            Some(empty) => empty.id,
            None => self.split(self.active, Split::Right).unwrap_or(self.active),
        };
        self.open_kind(target, kind)
    }

    /// Opens `kind` in `target`, or focuses the slot that already shows it: each module is one entity, except
    /// the Session, which may be open in several slots. A kind that needs a payload is refused (`open_payload`).
    pub fn open_kind(&mut self, target: SlotId, kind: SlotKind) -> Opened {
        if kind == SlotKind::Empty || kind.needs_payload() || self.slot(target).is_none() {
            return Opened::Refused;
        }
        if let Some(open) = self.slots().into_iter().find(|s| s.kind == kind && !kind.can_repeat()) {
            self.activate(open.id);
            return Opened::Focused(open.id);
        }
        if self.slot(target).is_some_and(|s| s.kind == kind) {
            self.activate(target);
            return Opened::Focused(target);
        }
        if let Some((c, r)) = self.position(target) {
            self.columns[c].rows[r].slot.kind = kind;
        }
        self.recall_session(target);
        self.prune_sessions();
        self.activate(target);
        Opened::Opened(target)
    }

    /// Drags the gutter right of column `index` so the column to its left weighs `left`; the pair's total stays.
    pub fn resize_columns(&mut self, index: usize, left: f32) -> bool {
        if index + 1 >= self.columns.len() {
            return false;
        }
        let total: f32 = self.columns.iter().map(|c| c.weight).sum();
        let pair = self.columns[index].weight + self.columns[index + 1].weight;
        let Some(left) = clamp_pair(left, pair, total) else { return false };
        let changed = (left - self.columns[index].weight).abs() > f32::EPSILON;
        self.columns[index].weight = left;
        self.columns[index + 1].weight = pair - left;
        changed
    }

    /// Drags the gutter under row `index` of column `column` so the row above weighs `top`.
    pub fn resize_rows(&mut self, column: usize, index: usize, top: f32) -> bool {
        let Some(col) = self.columns.get_mut(column) else { return false };
        if index + 1 >= col.rows.len() {
            return false;
        }
        let total: f32 = col.rows.iter().map(|c| c.weight).sum();
        let pair = col.rows[index].weight + col.rows[index + 1].weight;
        let Some(top) = clamp_pair(top, pair, total) else { return false };
        let changed = (top - col.rows[index].weight).abs() > f32::EPSILON;
        col.rows[index].weight = top;
        col.rows[index + 1].weight = pair - top;
        changed
    }
}

#[path = "grid_drop.rs"]
mod drop_ops;

#[path = "grid_sessions.rs"]
mod session_ops;

#[path = "grid_payload.rs"]
mod payload_ops;

#[path = "grid_restore.rs"]
mod restore_ops;

pub(crate) use restore_ops::{ColumnSnapshot, GridSnapshot, RowSnapshot};

#[cfg(test)]
#[path = "grid_model_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "grid_suites.rs"]
mod suites;
