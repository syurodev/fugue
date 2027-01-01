//! The grid as plain data (FUG-436): what is saved of it and what a saved layout is checked against before it becomes
//! a grid again.
//!
//! Purpose: `snapshot` reads the grid's shape, kinds, session ids, payloads, active and maximized slot; `restore` builds a
//! grid from such data that may be stale or hand-edited, clamping what can be clamped and refusing (None) what cannot, so the
//! model's rules (limits, weights, one entity per kind, a session shown once, one slot per payload owner) hold whatever the
//! data said.
//! Owner: the store layer. Callers: `layout_doc.rs`.

use std::collections::HashSet;
use std::sync::Arc;

use super::*;
use crate::code_tabs::CodeState;
use crate::grid_types::MIN_SHARE;

/// One cell of a snapshot.
#[derive(Clone, PartialEq)]
pub(crate) struct RowSnapshot {
    pub weight: f32,
    pub kind: SlotKind,
    /// The session of a Session slot; a Session slot with none is not saved as one.
    pub session: Option<String>,
    /// The payload of a Memory slot; one of those with none is not saved as one.
    pub payload: Option<Arc<SlotPayload>>,
}

// A session id and a payload's ids and paths are never printed.
impl std::fmt::Debug for RowSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RowSnapshot").field("weight", &self.weight).field("kind", &self.kind).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ColumnSnapshot {
    pub weight: f32,
    pub rows: Vec<RowSnapshot>,
}

/// The grid in reading order: `active` and `maximized` count slots column by column, row by row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GridSnapshot {
    pub columns: Vec<ColumnSnapshot>,
    pub active: usize,
    pub maximized: Option<usize>,
    /// The open files of the Code module, kept whether or not a slot shows them.
    pub code: CodeState,
    /// The workspace the Database slot was opened from.
    pub database_workspace: Option<String>,
}

impl GridSnapshot {
    /// The grid as if its Subagents slots were closed: no run is saved, and no hole is left where one was (FUG-712).
    pub(crate) fn without_runs(&self) -> Self {
        let mut kept = self.clone();
        let (mut at, mut gone) = (0, Vec::new());
        for column in &mut kept.columns {
            column.rows.retain(|row| {
                let run = row.kind == SlotKind::Subagents;
                if run {
                    gone.push(at);
                }
                at += 1;
                !run
            });
        }
        kept.columns.retain(|column| !column.rows.is_empty());
        if kept.columns.is_empty() {
            let row = RowSnapshot { weight: 1.0, kind: SlotKind::Empty, session: None, payload: None };
            kept.columns.push(ColumnSnapshot { weight: 1.0, rows: vec![row] });
        }
        // The active slot, or the one before it in reading order.
        let moved = |ix: usize| ix - gone.iter().filter(|left| **left <= ix).count().min(ix);
        (kept.active, kept.maximized) = (moved(self.active), self.maximized.filter(|ix| !gone.contains(ix)).map(moved));
        kept
    }
}

impl GridModel {
    pub fn code(&self) -> &CodeState {
        &self.code
    }

    /// A change is saved with the layout.
    pub fn code_mut(&mut self) -> &mut CodeState {
        &mut self.code
    }

    /// The workspace the Database slot was opened from. It is kept while the slot is closed too.
    pub fn database_workspace(&self) -> Option<&str> {
        self.database_workspace.as_deref()
    }

    /// A change is saved with the layout.
    pub fn set_database_workspace(&mut self, workspace_id: &str) {
        self.database_workspace = Some(workspace_id.to_owned());
    }

    /// The session of the slot focused last that has one, whatever has the focus now: the one it shows, or the one
    /// it left for another module.
    pub fn recent_session(&self) -> Option<&str> {
        self.recent.iter().rev().find_map(|id| self.session_in(*id).or_else(|| self.left.get(id).map(String::as_str)))
    }

    /// The grid as data. A Session slot that shows no session (a new-session draft) is an Empty slot in it.
    pub(crate) fn snapshot(&self) -> GridSnapshot {
        let columns = self
            .columns
            .iter()
            .map(|column| ColumnSnapshot {
                weight: column.weight,
                rows: column
                    .rows
                    .iter()
                    .map(|cell| {
                        let session = self.session_in(cell.slot.id).map(str::to_owned);
                        let payload = self.payloads.get(&cell.slot.id).cloned();
                        let kind = if cell.slot.kind == SlotKind::Session && session.is_none() { SlotKind::Empty } else { cell.slot.kind };
                        RowSnapshot { weight: cell.weight, kind, session, payload }
                    })
                    .collect(),
            })
            .collect();
        let index = |id: SlotId| self.slots().iter().position(|s| s.id == id);
        GridSnapshot {
            code: self.code.clone(),
            database_workspace: self.database_workspace.clone(),
            columns,
            active: index(self.active).unwrap_or(0),
            maximized: self.maximized.and_then(index),
        }
    }

    /// A grid from data that may be stale or hand-edited. Past the limits, columns and rows are cut; a column with no row is
    /// dropped; a kind that is already open, a Session slot whose session is empty or shown already, and a Memory slot
    /// with no usable payload or an owner another slot has, become Empty; weights
    /// that are unusable become equal and every share is lifted to the minimum; an `active` out of range is the first slot,
    /// a `maximized` out of range is none, and a maximized slot is the active one. None when no slot is left or the result
    /// breaks a rule of the model.
    pub(crate) fn restore(snapshot: GridSnapshot) -> Option<Self> {
        let mut columns = Vec::new();
        let mut sessions = HashMap::new();
        let mut payloads: HashMap<SlotId, Arc<SlotPayload>> = HashMap::new();
        let (mut open, mut shown) = (HashSet::new(), HashSet::new());
        let mut next = 1u32;
        for column in snapshot.columns.into_iter().take(MAX_COLUMNS) {
            let mut rows = Vec::new();
            for row in column.rows.into_iter().take(MAX_ROWS) {
                let id = SlotId(next);
                next += 1;
                let mut kind = row.kind;
                if !kind.can_repeat() && !open.insert(kind) {
                    kind = SlotKind::Empty;
                }
                if kind == SlotKind::Session {
                    match row.session.filter(|session| !session.is_empty() && shown.insert(session.clone())) {
                        Some(session) => {
                            sessions.insert(id, session);
                        }
                        None => kind = SlotKind::Empty,
                    }
                }
                if kind.needs_payload() {
                    let usable =
                        |p: &Arc<SlotPayload>| p.kind() == kind && p.is_usable() && !payloads.values().any(|other| other.same_owner(p));
                    match row.payload.filter(usable) {
                        Some(payload) => {
                            payloads.insert(id, payload);
                        }
                        None => kind = SlotKind::Empty,
                    }
                }
                rows.push(Cell { slot: Slot { id, kind }, weight: row.weight });
            }
            if !rows.is_empty() {
                let mut column = Column { weight: column.weight, rows };
                normalize_rows(&mut column);
                columns.push(column);
            }
        }
        if columns.is_empty() {
            return None;
        }
        normalize_columns(&mut columns);
        let mut grid = Self {
            columns,
            active: SlotId(1),
            maximized: None,
            next_id: next,
            sessions,
            left: HashMap::new(),
            payloads,
            recent: Vec::new(),
            code: snapshot.code,
            database_workspace: snapshot.database_workspace,
        };
        let slots = grid.slots();
        let maximized = snapshot.maximized.and_then(|i| slots.get(i)).map(|s| s.id);
        grid.active = maximized.or_else(|| slots.get(snapshot.active).map(|s| s.id)).unwrap_or(slots[0].id);
        grid.maximized = maximized;
        // It was in use last: a file pressed later does not take it for the one left longest.
        grid.recent.push(grid.active);
        grid.is_consistent().ok().map(|()| grid)
    }

    /// Every rule the model keeps whatever was done to it, as the first one that is broken (the tests' `check` panics with it).
    pub(crate) fn is_consistent(&self) -> Result<(), &'static str> {
        let slots = self.slots();
        let ids: HashSet<SlotId> = slots.iter().map(|s| s.id).collect();
        let usable = |w: f32| w.is_finite() && w > 0.0;
        let shares_ok = |weights: Vec<f32>| {
            let total: f32 = weights.iter().sum();
            weights.iter().all(|w| usable(*w) && *w >= MIN_SHARE * total - 1e-4)
        };
        let rule = |ok: bool, text: &'static str| if ok { Ok(()) } else { Err(text) };
        rule((1..=MAX_COLUMNS).contains(&self.columns.len()), "the column count is outside 1..=3")?;
        for column in &self.columns {
            rule((1..=MAX_ROWS).contains(&column.rows.len()), "a column's row count is outside 1..=2")?;
            rule(shares_ok(column.rows.iter().map(|r| r.weight).collect()), "a row weight is unusable or under the minimum share")?;
        }
        rule(shares_ok(self.columns.iter().map(|c| c.weight).collect()), "a column weight is unusable or under the minimum share")?;
        rule(ids.len() == slots.len(), "a slot id is used twice")?;
        rule(ids.contains(&self.active), "the active slot does not exist")?;
        rule(self.maximized.is_none_or(|m| ids.contains(&m) && m == self.active), "the maximized slot is not the active one")?;
        let kinds: Vec<SlotKind> = slots.iter().map(|s| s.kind).filter(|k| !k.can_repeat()).collect();
        rule(kinds.iter().collect::<HashSet<_>>().len() == kinds.len(), "a kind is open twice")?;
        let shown = self.shown_sessions();
        rule(shown.iter().collect::<HashSet<_>>().len() == shown.len(), "a session is shown twice")?;
        rule(
            slots.iter().all(|s| s.kind == SlotKind::Session || self.session_in(s.id).is_none()),
            "a slot that is not a Session slot shows a session",
        )?;
        rule(self.sessions.keys().all(|id| ids.contains(id)), "a session is kept for a slot that is gone")?;
        rule(
            self.left.keys().all(|id| slots.iter().any(|s| s.id == *id && !matches!(s.kind, SlotKind::Session | SlotKind::Empty))),
            "a left session is kept for a slot that is gone, empty or a Session slot",
        )?;
        self.payloads_consistent()
    }
}
