//! The fixed pool of window ids (FUG-430). The host keeps at most 16 saved windows and `DeleteWindow` is not offered to this
//! client, so the app never makes up ids: the main window is slot 0 (`MAIN_WINDOW_ID`) and seven more fixed UUIDs follow. A
//! new window takes the lowest id no open window holds, so reopening "window 2" brings its last layout back.

use crate::layout::{MAIN_WINDOW_ID, WINDOW_IDS};

/// How many main windows can be open at once.
pub const MAX_WINDOWS: usize = WINDOW_IDS.len();

/// The lowest pool id that none of `open` holds, or `None` when every id is taken (the app disables New window).
pub fn lowest_free(open: &[&str]) -> Option<&'static str> {
    WINDOW_IDS.iter().copied().find(|id| !open.contains(id))
}

/// The place of `id` in the pool (0 is the main window's), or `None` for an id that is not in it.
pub fn pool_index(id: &str) -> Option<usize> {
    WINDOW_IDS.iter().position(|pooled| *pooled == id)
}

/// True for the first slot, the window the app opens at launch and the one a Dock reopen brings back.
pub fn is_main(id: &str) -> bool {
    id == MAIN_WINDOW_ID
}

#[cfg(test)]
#[path = "window_pool_tests.rs"]
mod tests;
