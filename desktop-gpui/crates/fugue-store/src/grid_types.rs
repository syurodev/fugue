//! The slot grid's vocabulary: the ids, kinds, cells, limits, presets and the weight arithmetic the model uses.
//!
//! Purpose: keep `grid_model.rs` to the operations themselves.
//! Owner: the store layer (FUG-429).
//! Callers: `grid_model`, and `fugue-app` through the crate's re-exports.

/// Most columns the grid holds.
pub const MAX_COLUMNS: usize = 3;
/// Most rows one column holds.
pub const MAX_ROWS: usize = 2;
/// The least share of one axis a slot may keep when a gutter is dragged, so none collapses.
pub const MIN_SHARE: f32 = 0.15;

/// A slot's identity. It survives moves, so a view keeps its place in the model while it changes cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SlotId(pub(crate) u32);

impl SlotId {
    /// The number the views use in element ids.
    pub fn get(self) -> u32 {
        self.0
    }
}

/// What a slot shows. A `Session`, `File` or `Memory` slot belongs to an owner (a session or a workspace), so several of
/// each can be open, one per owner; every other module kind is one entity in the window and can be open once. What a
/// slot holds beside its kind is kept by the grid (`grid_sessions.rs`, `grid_payload.rs`), so the kind stays small.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotKind {
    Session,
    Inbox,
    Accounts,
    Vault,
    /// Non-persisted master-detail slot showing a session's subagent runs (FUG-555).
    Subagents,
    /// Open files in tabs, of one session or of a workspace root.
    File,
    /// The team board (Electron's `tasks`, titled Teams).
    Tasks,
    /// The task hub (Electron's `workitems`, titled Tasks).
    Workitems,
    /// The memory of one workspace.
    Memory,
    Ssh,
    Api,
    Database,
    ArgoCd,
    Empty,
}

impl SlotKind {
    /// True for the kinds more than one slot may hold at once.
    pub fn can_repeat(self) -> bool {
        matches!(self, Self::Session | Self::File | Self::Memory | Self::Empty)
    }

    /// True for the kinds that are nothing without a payload: `open_kind` refuses them, `open_payload` opens them.
    pub fn needs_payload(self) -> bool {
        matches!(self, Self::File | Self::Memory)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub id: SlotId,
    pub kind: SlotKind,
}

/// One slot with its share of its column's height.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub slot: Slot,
    pub weight: f32,
}

/// A column with its share of the grid's width and the cells from top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub weight: f32,
    pub rows: Vec<Cell>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    Right,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Where on a target slot a dragged slot is let go (FUG-434). Left and Right put it in a new column beside the
/// target's column, Top and Bottom into the target's column above or below it, Center swaps the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Left,
    Right,
    Top,
    Bottom,
    Center,
}

/// The middle share of each axis of a target slot that means swap: 40% of the width and 40% of the height.
const CENTER_SHARE: f32 = 0.4;

impl DropZone {
    /// The zone for a pointer at (`fx`, `fy`), each in 0..=1 across the target slot from its top left corner: the
    /// centre 40% x 40% is `Center`, anywhere else the nearest edge decides. `None` when the pointer is outside.
    pub fn at(fx: f32, fy: f32) -> Option<Self> {
        if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) {
            return None;
        }
        let half = CENTER_SHARE / 2.0;
        if (fx - 0.5).abs() <= half && (fy - 0.5).abs() <= half {
            return Some(Self::Center);
        }
        let edges = [(fx, Self::Left), (1.0 - fx, Self::Right), (fy, Self::Top), (1.0 - fy, Self::Bottom)];
        edges.into_iter().reduce(|best, edge| if edge.0 < best.0 { edge } else { best }).map(|(_, zone)| zone)
    }
}

/// The arrangements the title bar's Arrange layout menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    OneUp,
    TwoUp,
    TwoByTwo,
}

impl Preset {
    /// Columns and rows per column.
    pub(crate) fn shape(self) -> (usize, usize) {
        match self {
            Self::OneUp => (1, 1),
            Self::TwoUp => (2, 1),
            Self::TwoByTwo => (2, 2),
        }
    }
}

/// What opening a kind did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The kind now shows in this slot, which is active.
    Opened(SlotId),
    /// The kind was already open in this slot, which is active now.
    Focused(SlotId),
    /// Nothing changed: `Empty` is not a module, or the slot is unknown.
    Refused,
}

/// How a session is brought to the grid from the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOpening {
    /// A plain click: the active Session slot takes it, else it opens as `Beside` would, and as a last resort
    /// replaces the active slot.
    Plain,
    /// Cmd/Ctrl+click: next to the active slot, in an Empty slot or a split to the right; refused at the limits.
    Beside,
}

/// What bringing a session to the grid did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    /// The session was already shown: its slot is active now.
    Focused(SlotId),
    /// The active Session slot now shows it instead of its old session.
    Replaced(SlotId),
    /// A slot that was Empty (or made by a split, or the active one as a last resort) is a Session slot showing it.
    Opened(SlotId),
    /// Nothing changed: the grid is at its limits, or the session id is empty.
    Refused,
}

/// Scales `weights` so they add up to their count, which keeps the ratios; anything unusable becomes equal.
pub(crate) fn normalize(weights: &mut [f32]) {
    let sum: f32 = weights.iter().sum();
    let usable = sum.is_finite() && sum > 0.0 && weights.iter().all(|w| w.is_finite() && *w > 0.0);
    let scale = if usable { weights.len() as f32 / sum } else { 0.0 };
    for w in weights {
        *w = if usable { *w * scale } else { 1.0 };
    }
}

/// Lifts every weight under `MIN_SHARE` of the total up to it and takes the room from the larger ones, so a split
/// of a small slot cannot leave a slot the gutters cannot grow again. The total stays.
fn floor_shares(weights: &mut [f32]) {
    let total: f32 = weights.iter().sum();
    let least = MIN_SHARE * total;
    let deficit: f32 = weights.iter().filter(|w| **w < least).map(|w| least - w).sum();
    let surplus: f32 = weights.iter().filter(|w| **w > least).map(|w| w - least).sum();
    if deficit <= 0.0 || surplus <= 0.0 {
        return;
    }
    let keep = (1.0 - deficit / surplus).max(0.0);
    for w in weights {
        *w = if *w < least { least } else { least + (*w - least) * keep };
    }
}

pub(crate) fn normalize_columns(columns: &mut [Column]) {
    let mut weights: Vec<f32> = columns.iter().map(|c| c.weight).collect();
    normalize(&mut weights);
    floor_shares(&mut weights);
    for (column, w) in columns.iter_mut().zip(weights) {
        column.weight = w;
    }
}

pub(crate) fn normalize_rows(column: &mut Column) {
    let mut weights: Vec<f32> = column.rows.iter().map(|c| c.weight).collect();
    normalize(&mut weights);
    floor_shares(&mut weights);
    for (cell, w) in column.rows.iter_mut().zip(weights) {
        cell.weight = w;
    }
}

/// The new left (or top) weight of a gutter's pair when it is dragged to `want`: the pair's total stays, and
/// neither side drops below `MIN_SHARE` of the axis' total.
pub(crate) fn clamp_pair(want: f32, pair: f32, axis_total: f32) -> Option<f32> {
    if !want.is_finite() {
        return None;
    }
    let least = (MIN_SHARE * axis_total).min(pair / 2.0);
    Some(want.clamp(least, pair - least))
}
