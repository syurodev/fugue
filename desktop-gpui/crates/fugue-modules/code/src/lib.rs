//! The Code module (FUG-496): the files of one workspace in tabs, each read from the host, shown read-only.
//!
//! Purpose: the Code slot: its tabs, its path line and the file in view. The file's text is untrusted.
//! Owner: the code module (FUG-496).
//! Callers: `fugue-app`.

mod body;
mod follow;
mod keys;
mod reading;
mod slot;
mod tabs;
mod words;

pub use keys::{bind_keys, CloseTab, NextTab, PreviousTab, KEY_CONTEXT};
pub use slot::{CodeAction, CodeSlot};
pub use words::tab_key;
