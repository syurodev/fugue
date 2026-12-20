//! The palette's decisions as pure functions (FUG-431): which overlay a chord opens, what a picked row may do, and when
//! the list must be built again. The frame only carries the answers out, so the vault property (nothing from behind
//! the gate is listed or acted on, even when the vault locks while the palette is open) is tested here, not inferred.

use crate::palette_commands::{runnable, CommandSpec, Facts};
use crate::palette_list::{Mode, Pick};

/// What a chord does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Opening {
    /// The chord belongs to something else (an IME composition) and is ignored.
    Ignored,
    Open(Mode),
}

/// Which overlay Cmd/Ctrl+K or +P opens. Behind the vault gate Quick Open is never opened: the Command Palette opens
/// instead, and says why the list is short.
pub(crate) fn opening(mode: Mode, facts: &Facts, composing: bool) -> Opening {
    match (composing, mode, facts.gated) {
        (true, ..) => Opening::Ignored,
        (false, Mode::QuickOpen, true) => Opening::Open(Mode::Commands),
        (false, mode, _) => Opening::Open(mode),
    }
}

/// What a picked row may do, decided from the facts at the moment of the pick (not those the row was listed with).
#[derive(Clone, Copy)]
pub(crate) enum Allowed {
    Command(&'static CommandSpec),
    Session,
    Workspace,
    /// Stale, off, or behind the gate: nothing happens.
    Nothing,
}

pub(crate) fn allowed(pick: &Pick, facts: &Facts) -> Allowed {
    match pick {
        Pick::Command(id) => runnable(id, facts).map_or(Allowed::Nothing, Allowed::Command),
        Pick::Session(_) if !facts.gated => Allowed::Session,
        Pick::Workspace(_) if !facts.gated => Allowed::Workspace,
        Pick::Session(_) | Pick::Workspace(_) => Allowed::Nothing,
    }
}

/// What a list was built from. The same key means the same list, so a frame notification that changed none of it (a
/// transcript row streaming in) rebuilds nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListKey {
    mode: Mode,
    query: String,
    facts: Facts,
    /// The sidebar tree's revision; only Quick Open reads the tree, so a command list ignores it.
    tree_rev: u64,
}

impl ListKey {
    pub(crate) fn new(mode: Mode, query: &str, facts: Facts, tree_rev: u64) -> Self {
        let tree_rev = if mode == Mode::QuickOpen { tree_rev } else { 0 };
        Self { mode, query: query.to_owned(), facts, tree_rev }
    }
}

#[cfg(test)]
#[path = "palette_decide_tests.rs"]
mod tests;
