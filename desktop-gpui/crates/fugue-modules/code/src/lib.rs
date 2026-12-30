//! The Code module (FUG-496): the files of one workspace in tabs, each read from the host, shown read-only.
//!
//! Purpose: the Code slot: its tabs, its path line and the file in view. The file's text is untrusted.
//! Owner: the code module (FUG-496).
//! Callers: `fugue-app`.

mod body;
mod changes_bar;
mod follow;
mod keys;
mod marks;
mod old_block;
mod page_marks;
mod reading;
mod slot;
mod tabs;
mod unfold;
mod words;

pub use changes_bar::Step;
pub use keys::{bind_keys, CloseTab, NextChange, NextTab, PreviousChange, PreviousTab, KEY_CONTEXT};
pub use slot::{CodeAction, CodeSlot};
pub use words::tab_key;
